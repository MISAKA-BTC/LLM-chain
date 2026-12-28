//! RFC-0010 §11.2. Native checks for an explicitly versioned, RequiresR
//! Open only. No codec or signature domain is allocated here. In particular
//! r1 Join alone cannot populate the authenticated predecessor and catalogue.
//! The native fold supplies bounded projections of its selected prefix; none
//! of the types below are wire inputs, persisted flags or spend authorities.

use super::super::positive_assignment::CheckedInitialFundingRelayV2;
use super::terminal::FixedTariff;
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    AssignmentFeeScheduleV2, check_join_owner_v2, qualify_assignment_prover_funding_output_v2, relay_origin_precedes_v2,
};
use misaka_palw_positive_contract::{
    ContractError,
    assignment::{
        AssignmentRoleV2,
        funding_relay::{FundingRelayTermsV2, RelayFundingPurposeV2, RelayTargetV2},
        funding_relay_rows::FundingRelayBindingV2,
        role_actions::AssignmentProverJoinV2,
        rows::{AssignmentProverFundingRow, AssignmentRoleAuthorizationV2, AssignmentRoleRow, AssignmentStatusV2},
    },
    identity::{PUBKEY_BYTES, SIGNATURE_BYTES},
    messages::ClaimStatus,
    rows::AcceptedOrigin,
};

/// Shared with the r1 refusal path. An active Case is necessary but can
/// never supply a missing signature, extension or funding registration.
pub(in crate::palw_state_v2) fn case_accepts(status: ClaimStatus, daa: u64, deadline: u64) -> bool {
    matches!(status, ClaimStatus::ResultCommitted | ClaimStatus::Pending) && daa < deadline
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Work {
    pub attempts: u32,
    pub build: u64,
    pub submitted: u64,
    pub retained: u64,
}
impl Work {
    fn fits(self, cap: Self) -> bool {
        self.attempts <= cap.attempts && self.build <= cap.build && self.submitted <= cap.submitted && self.retained <= cap.retained
    }
    fn remaining(self, used: Self) -> Option<Self> {
        Some(Self {
            attempts: self.attempts.checked_sub(used.attempts)?,
            build: self.build.checked_sub(used.build)?,
            submitted: self.submitted.checked_sub(used.submitted)?,
            retained: self.retained.checked_sub(used.retained)?,
        })
    }
    fn check(self, spent: Self, held: Self, personal: Self, required: Self) -> Option<()> {
        let left = self.remaining(spent)?.remaining(held)?;
        (required.attempts > 0 && required.fits(personal) && personal.fits(left)).then_some(())
    }
}

/// Authenticated start and optional final failure for a single unit. An
/// absent failure covers both ongoing and completed work. A missing
/// history must not be projected as an empty slice by the native reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Started {
    pub unit: Digest,
    pub start: AcceptedMaterial,
    pub owner: AcceptedMaterial,
    pub final_failure: Option<AcceptedMaterial>,
}

/// Original role and previous successful joins in native acceptance order.
/// Retiring a role must never transfer its attempts, earnings or liability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seat {
    pub admission: AcceptedMaterial,
    pub bond: NativeOutpoint,
    pub ordinal: u32,
}
fn active_at(seats: &[Seat], at: AcceptedOrigin) -> Option<Seat> {
    seats.iter().rev().find(|s| relay_origin_precedes_v2(s.admission.origin, at)).copied()
}
fn owner_history(seats: &[Seat], attempts: &[Started], at: AcceptedOrigin) -> bool {
    attempts.iter().enumerate().all(|(i, a)| {
        active_at(seats, a.start.origin).is_some_and(|s| s.admission == a.owner)
            && relay_origin_precedes_v2(a.start.origin, at)
            && (i == 0 || relay_origin_precedes_v2(attempts[i - 1].start.origin, a.start.origin))
            && may_assign(a.unit, &attempts[..i], a.start.origin)
            && a.final_failure
                .is_none_or(|f| relay_origin_precedes_v2(a.start.origin, f.origin) && relay_origin_precedes_v2(f.origin, at))
    })
}

fn next_seat(
    head: Seat,
    signed: Seat,
    ordinal: u32,
    admission: AcceptedMaterial,
    bond: NativeOutpoint,
    candidate_limit: u32,
    join_limit: u32,
) -> Option<Seat> {
    if head != signed
        || head.ordinal.checked_add(1)? != ordinal
        || ordinal > join_limit
        || ordinal.checked_add(3)? > candidate_limit
        || head.bond == bond
        || !relay_origin_precedes_v2(head.admission.origin, admission.origin)
    {
        return None;
    }
    Some(Seat { admission, bond, ordinal })
}

/// The call site must supply the complete earlier attempts for this unit.
/// Never treat a failed attempt as negative consumption of the Case budget.
pub(super) fn may_assign(unit: Digest, previous: &[Started], now: AcceptedOrigin) -> bool {
    let mut last = None;
    for a in previous.iter().filter(|a| a.unit == unit) {
        let Some(failed) = a.final_failure else { return false };
        if !relay_origin_precedes_v2(a.owner.origin, a.start.origin)
            || !relay_origin_precedes_v2(a.start.origin, failed.origin)
            || !relay_origin_precedes_v2(failed.origin, now)
            || last.is_some_and(|p| !relay_origin_precedes_v2(p, a.start.origin))
        {
            return false;
        }
        last = Some(failed.origin);
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Addition {
    pub signatures: u64,
    pub bytes: u64,
    pub replay: u64,
    pub writes: u64,
    pub reserved: u64,
    pub liability: u64,
    pub fee: u64,
    pub capital: u64,
}
impl Addition {
    fn debit(self, used: Self) -> Option<Self> {
        Some(Self {
            signatures: self.signatures.checked_sub(used.signatures)?,
            bytes: self.bytes.checked_sub(used.bytes)?,
            replay: self.replay.checked_sub(used.replay)?,
            writes: self.writes.checked_sub(used.writes)?,
            reserved: self.reserved.checked_sub(used.reserved)?,
            liability: self.liability.checked_sub(used.liability)?,
            fee: self.fee.checked_sub(used.fee)?,
            capital: self.capital.checked_sub(used.capital)?,
        })
    }
}

/// Incremental fixed material only: exclude already covered items and
/// liabilities, Case resources and the separate registration charge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Measured {
    pub signatures: u64,
    pub replay: u64,
    pub writes: u64,
    pub bytes: u64,
    pub reserved: u64,
    pub liability: u64,
}
impl Measured {
    fn charge(self, prices: AssignmentFeeScheduleV2, accepted: u64, check_at: u64) -> Option<(Addition, u64)> {
        prices.validate().ok()?;
        if self.bytes == 0
            || self.reserved < self.bytes
            || self.signatures == 0
            || self.replay == 0
            || self.writes == 0
            || accepted >= check_at
        {
            return None;
        }
        let tariff = FixedTariff::from(&prices);
        let (admission, retention) = tariff.fees(self.signatures, self.bytes, self.replay, self.writes, accepted, check_at)?;
        let fee = admission.checked_add(retention)?;
        let capital = self.reserved.checked_mul(prices.capital_per_retained_byte)?.checked_add(self.liability)?;
        fee.checked_add(capital)?;
        Some((
            Addition {
                signatures: self.signatures,
                bytes: self.bytes,
                replay: self.replay,
                writes: self.writes,
                reserved: self.reserved,
                liability: self.liability,
                fee,
                capital,
            },
            admission,
        ))
    }
}

/// Only the accepted Open's three-party extension and its matching
/// authenticated J extension can supply these fields. Keep the old r1
/// purpose signature and relay verification independent.
pub(super) struct OriginalJoin<'a> {
    pub open: AcceptedMaterial,
    pub bundle: Digest,
    pub limits: Addition,
    pub catalogues: &'a [Digest],
    pub refund_before: u64,
    pub worker_key: &'a [u8; PUBKEY_BYTES],
}
pub(super) struct SignedJoin<'a> {
    pub prior: Seat,
    pub ordinal: u32,
    pub join: &'a AssignmentProverJoinV2,
    pub signature: &'a [u8; SIGNATURE_BYTES],
    pub catalogue: Digest,
}
/// All quantities are reconstructed at this prefix, not signed requests.
/// held excludes units already present in Case usage. The fixed-material
/// catalogue and lease are for the exact ordinal, never an entire ceiling.
pub(super) struct Prefix<'a> {
    pub seats: &'a [Seat],
    pub earlier: &'a [Addition],
    pub held: Work,
    pub required: Work,
    pub latest_duty: u64,
    pub last_claim: u64,
    pub earliest_finish: u64,
    pub started: &'a [Started],
    pub unallocated: &'a [Digest],
    pub catalogue: Digest,
    pub measured: Measured,
    pub lease: AcceptedMaterial,
    pub liability: AcceptedMaterial,
    pub admission: AcceptedMaterial,
    pub occupied: &'a [NativeOutpoint],
}

#[must_use]
pub(super) struct Prepared {
    pub retired: AssignmentRoleRow,
    pub successor: AssignmentRoleRow,
    pub account: AssignmentProverFundingRow,
    pub relay: CheckedInitialFundingRelayV2,
    pub next: Seat,
    pub incremental: Addition,
}

fn target(
    terms: &FundingRelayTermsV2,
    join: &AssignmentProverJoinV2,
    bundle: &misaka_palw_positive_contract::assignment::AssignmentAdmissionBundleV2,
    key: &[u8; PUBKEY_BYTES],
    point: NativeOutpoint,
    amount: u64,
    daa: u64,
) -> Result<(), ContractError> {
    terms.validate_shape()?;
    if terms.funding_purpose != RelayFundingPurposeV2::ProverJoin
        || terms.target != (RelayTargetV2::InitialProver { prover: join.prover, join: join.id() })
        || terms.contract_network != bundle.terms.network
        || terms.contract_ruleset != bundle.terms.ruleset
        || terms.contract_anchor != bundle.terms.branch_anchor
        || terms.assignment != join.assignment
        || terms.payer_bond != join.prover
        || terms.payer != join.payer
        || terms.funding_outpoint != point
        || terms.expected_amount != amount
        || terms.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(key).as_bytes()
        || daa >= terms.funding_admission_before_daa
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

fn bad() -> PalwStateV2Error {
    refused("missing or inconsistent selected T13 successor history")
}

impl TransitionBuilder<'_> {
    /// Non-mutating preparation for the *new* Open writer. No legacy action
    /// can supply the three-party extension or the signed predecessor. Do
    /// not install a subset: the successor, retired role, new lock, relay,
    /// original frame and reservation must share the native checkpoint.
    pub(super) fn prepare_successor(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        extension: Option<&OriginalJoin<'_>>,
        signed: &SignedJoin<'_>,
        prefix: &Prefix<'_>,
    ) -> Result<Prepared, PalwStateV2Error> {
        let open = extension.ok_or_else(bad)?;
        let join = signed.join;
        let rules = action.rules();
        let policy = rules.assignment_policy();
        let origin = action.origin();
        let now = ctx.daa_score;
        if !rules.funding_relay_profile().requires_relay()
            || origin.accepting_block.0 != ctx.block.as_bytes()
            || origin.accepted_daa != now
            || origin.accepted_blue_score != ctx.blue_score
            || origin.carrier_transaction.0 != action.transaction().id().as_bytes()
            || [prefix.lease, prefix.liability, prefix.admission].iter().any(|x| x.origin != origin)
        {
            return Err(bad());
        }
        // Reuse live eligibility, purpose signature, physical capacity,
        // cancellation, fresh output and predecessor lease checks.
        self.check_assignment_prover_join_v2(ctx, action, join, signed.signature)?;
        let rows = PositiveRowsV2::new(&self.state);
        let rooted = rows.assignment(join.assignment).map_err(refused)?;
        let row = &rooted.assignment;
        let (_, joins) = self.assignment_role_accounts_v2(row, policy.max_role_candidates, policy.max_prover_joins)?;
        if row.admission_material != open.open
            || open.bundle != row.bundle.id()
            || row.worker_key != *open.worker_key
            || row.assignment_policy != policy.id()
            || prefix.seats.len() != usize::try_from(joins).ok().and_then(|n| n.checked_add(1)).ok_or_else(bad)?
            || prefix.earlier.len() != joins as usize
            || prefix.seats.first().is_none_or(|s| s.bond != row.bundle.terms.prover || s.admission.origin != row.origin)
            || !relay_origin_precedes_v2(rooted.journal.origin, origin)
        {
            return Err(bad());
        }
        rows.check_assignment_projection_v2(
            &rooted,
            policy,
            rules.original_history_storage_limit_v2().ok_or_else(bad)?,
            prefix.seats.iter().skip(1).map(|s| Some(s.admission.origin)),
        )
        .map_err(refused)?;
        let head = *prefix.seats.last().ok_or_else(bad)?;
        let next = next_seat(
            head,
            signed.prior,
            signed.ordinal,
            prefix.admission,
            join.prover,
            policy.max_role_candidates,
            policy.max_prover_joins,
        )
        .ok_or_else(bad)?;
        let mut last = None;
        let mut current = None;
        for (i, s) in prefix.seats.iter().enumerate() {
            if s.ordinal as usize != i
                || s.bond == join.prover
                || last.is_some_and(|x| !relay_origin_precedes_v2(x, s.admission.origin))
            {
                return Err(bad());
            }
            let Some(NativeRowBody::AssignmentRole(role)) = rows
                .read(NativeRowKey::AssignmentRole { assignment: row.id(), role: AssignmentRoleV2::Prover, bond: s.bond })
                .map_err(refused)?
                .map(|v| v.body)
            else {
                return Err(bad());
            };
            if role.admission != s.admission || role.origin != s.admission.origin || role.retired != (s.ordinal != head.ordinal) {
                return Err(bad());
            }
            if i > 0 {
                let Some(NativeRowBody::AssignmentProverFunding(prior)) = rows
                    .read(NativeRowKey::AssignmentProverFunding { assignment: row.id(), prover: s.bond })
                    .map_err(refused)?
                    .map(|v| v.body)
                else {
                    return Err(bad());
                };
                let costs = prefix.earlier[i - 1];
                if prior.fee.initial != costs.fee
                    || prior.capital.initial != costs.capital
                    || prior.current_outpoint.is_some_and(|p| !prefix.occupied.contains(&p))
                {
                    return Err(bad());
                }
            }
            last = Some(role.origin);
            current = Some(role);
        }
        let mut retired = current.ok_or_else(bad)?;
        let mut deadline = row.prover_consent.build_before_daa.min(row.source_consent.service_before_daa);
        let source = row.source_consent.budget;
        let prover = row.prover_consent;
        let mut cap = Work {
            attempts: prover.max_attempts.min(source.witness_attempts).min(rules.positive_policy().max_attempts),
            build: prover.max_build_work.min(source.additional_work),
            submitted: prover.max_submitted_bytes.min(source.transmitted_bytes),
            retained: prover.max_retained_bytes.min(source.retained_bytes),
        };
        let mut used = Work::default();
        match (row.status, rooted.use_row) {
            (AssignmentStatusV2::Open, None) if join.case.is_none() && now < row.bundle.terms.result_before_daa => {
                if !prefix.started.is_empty() {
                    return Err(bad());
                }
            }
            (AssignmentStatusV2::Consumed { case, result }, Some(binding))
                if join.case == Some((case, result))
                    && binding.assignment == row.id()
                    && binding.binding.origin == binding.origin
                    && relay_origin_precedes_v2(binding.origin, origin) =>
            {
                let Some(NativeRowBody::Case(c)) = rows.read(NativeRowKey::Case(case)).map_err(refused)?.map(|v| v.body) else {
                    return Err(bad());
                };
                if c.case != case
                    || c.result != result
                    || c.service.case != case
                    || prefix.started.iter().any(|a| !relay_origin_precedes_v2(binding.origin, a.start.origin))
                {
                    return Err(bad());
                }
                let b = c.service.budget;
                c.usage.validate(&b).map_err(refused)?;
                deadline = deadline.min(c.service.deadline);
                cap.attempts = cap.attempts.min(b.witness_attempts);
                cap.build = cap.build.min(b.additional_work);
                cap.submitted = cap.submitted.min(b.transmitted_bytes);
                cap.retained = cap.retained.min(b.retained_bytes);
                used = Work {
                    attempts: c.usage.witness_attempts,
                    build: c.usage.additional_work,
                    submitted: c.usage.transmitted_bytes,
                    retained: c.usage.retained_bytes,
                };
            }
            _ => return Err(bad()),
        }
        let personal = Work {
            attempts: join.max_attempts,
            build: join.max_build_work,
            submitted: join.max_submitted_bytes,
            retained: join.max_retained_bytes,
        };
        cap.check(used, prefix.held, personal, prefix.required).ok_or_else(bad)?;
        if prefix.started.len() != used.attempts.checked_add(prefix.held.attempts).ok_or_else(bad)? as usize
            || prefix.unallocated.len() != prefix.required.attempts as usize
            || !owner_history(prefix.seats, prefix.started, origin)
            || prefix
                .unallocated
                .iter()
                .enumerate()
                .any(|(i, unit)| prefix.unallocated[..i].contains(unit) || !may_assign(*unit, prefix.started, origin))
        {
            return Err(bad());
        }
        let window = super::terminal::Window::new(
            source.retention_until,
            open.refund_before,
            policy.refund_window_daa,
            policy.check_window_daa,
            row.bundle.terms.reserve_until_daa,
            prefix.latest_duty,
            prefix.last_claim,
        )
        .ok_or_else(bad)?;
        let check_at = window.check_at;
        let refund = window.refund_at;
        if join.service_before_daa > deadline
            || prefix.earliest_finish < now
            || prefix.earliest_finish >= join.service_before_daa
            || join.retention_until_daa < prefix.latest_duty
            || join.retention_until_daa > refund
            || join.retention_until_daa < check_at
            || now >= check_at
        {
            return Err(bad());
        }
        let catalogue = open.catalogues.get(joins as usize).ok_or_else(bad)?;
        if catalogue.0 == [0; 64]
            || open.catalogues[..joins as usize].contains(catalogue)
            || open.catalogues.len() > policy.max_prover_joins as usize
        {
            return Err(bad());
        }
        if *catalogue != signed.catalogue || signed.catalogue != prefix.catalogue || prefix.measured.reserved > join.max_retained_bytes
        {
            return Err(bad());
        }
        let prices = rules.native_preimages().ok_or_else(bad)?.assignment_fees;
        if prices.id() != policy.assignment_fee_schedule || prices.reserve_id() != policy.reserve_schedule {
            return Err(bad());
        }
        let (addition, admission) = prefix.measured.charge(prices, now, check_at).ok_or_else(bad)?;
        let left = prefix.earlier.iter().try_fold(open.limits, |remaining, item| remaining.debit(*item)).ok_or_else(bad)?;
        left.debit(addition).ok_or_else(bad)?;
        let bond = self.state.bond(&PalwBondKeyV2(native_assignment_outpoint_v2(join.prover))).ok_or_else(bad)?;
        let key: &[u8; PUBKEY_BYTES] = bond.pubkey.as_slice().try_into().map_err(refused)?;
        let tx = action.transaction();
        let output = qualify_assignment_prover_funding_output_v2(
            &row.bundle,
            join,
            key,
            tx,
            action.current_output(),
            addition.fee,
            addition.capital,
            now,
        )
        .map_err(refused)?;
        if rooted.funding.current_outpoint.is_some_and(|p| !prefix.occupied.contains(&p))
            || output.amount() == 0
            || output.outpoint() == rooted.funding.original_outpoint
            || prefix.occupied.contains(&output.outpoint())
            || tx.inputs.iter().any(|i| prefix.occupied.iter().any(|p| i.previous_outpoint == native_assignment_outpoint_v2(*p)))
        {
            return Err(bad());
        }
        let mut relay =
            self.check_pending_initial_f_relay_v2(ctx, action, RelayFundingPurposeV2::ProverJoin, output.outpoint(), key, &|t| {
                target(t, join, &row.bundle, key, output.outpoint(), output.amount(), now)
            })?;
        let registration = relay.custody.material.origin;
        if !relay_origin_precedes_v2(row.origin, registration)
            || !relay_origin_precedes_v2(registration, origin)
            || registration.accepting_block == origin.accepting_block
            || relay.service_cutoff < open.refund_before
        {
            return Err(bad());
        }
        relay.custody.binding = Some(FundingRelayBindingV2 {
            origin,
            original_funding: output.outpoint(),
            predecessor: None,
            original_contract: join.id(),
            reservation: prefix.lease,
        });
        let successor = AssignmentRoleRow {
            assignment: row.id(),
            role: AssignmentRoleV2::Prover,
            bond: join.prover,
            key: *key,
            signature: *signed.signature,
            bundle: row.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Joined(*join),
            admission: prefix.admission,
            funding: Some(AcceptedMaterial { origin, digest: join.id() }),
            lease: prefix.lease,
            origin,
            retired: false,
        };
        let [_, fee, capital, surplus] = output.initial_legs();
        let account = AssignmentProverFundingRow {
            assignment: row.id(),
            consent: *join,
            payer_key: *key,
            payer_signature: *signed.signature,
            funding_origin: origin,
            original_outpoint: output.outpoint(),
            current_outpoint: Some(output.outpoint()),
            initial_locked: output.amount(),
            fee,
            capital,
            surplus,
            earned_service_due: admission,
            liability_floor: addition.capital,
            reservation: prefix.lease,
            liability: prefix.liability,
            last_settlement: None,
        };
        check_join_owner_v2(row, &successor, &account).map_err(refused)?;
        retired.retired = true;
        Ok(Prepared { retired, successor, account, relay, next, incremental: addition })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::rows::NativeHash64;

    fn point(i: u8) -> NativeOutpoint {
        NativeOutpoint { transaction: NativeHash64([i; 64]), index: 1 }
    }
    fn accepted(i: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            digest: Digest([i; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([88; 64]),
                carrier_block: NativeHash64([88; 64]),
                carrier_transaction: NativeHash64([i; 64]),
                accepted_tx_ordinal: i.into(),
                event_ordinal: 0,
                accepted_daa: 100,
                accepted_blue_score: 51,
            },
        }
    }
    fn first() -> Seat {
        Seat { admission: accepted(1), bond: point(1), ordinal: 0 }
    }

    #[test]
    fn only_live_assigned_case_before_original_cutoff_passes_the_join_window() {
        use ClaimStatus::*;
        for status in [ResultCommitted, Pending] {
            assert!(case_accepts(status, 99, 100));
            assert!(!case_accepts(status, 100, 100));
            assert!(!case_accepts(status, 101, 100));
        }
        for status in [PositivePassed, ClaimRefuted, EndedUnverified, Revoked] {
            assert!(!case_accepts(status, 99, 100));
        }
    }

    #[test]
    fn all_six_join_orders_keep_retired_work_and_reject_same_daa_stale_heads() {
        for order in [[2u8, 3, 4], [2, 4, 3], [3, 2, 4], [3, 4, 2], [4, 2, 3], [4, 3, 2]] {
            let mut seats = vec![first()];
            let unit = Digest([10; 64]);
            let mut attempts = [Started { unit, start: accepted(2), owner: first().admission, final_failure: None }];
            for (i, n) in order.into_iter().enumerate() {
                let head = seats[i];
                let admission = accepted(i as u8 + 3);
                let ordinal = i as u32 + 1;
                let next = next_seat(head, head, ordinal, admission, point(n), 6, 3).unwrap();
                assert!(next_seat(head, head, ordinal + 1, admission, point(n), 6, 3).is_none());
                assert!(next_seat(next, head, ordinal + 1, accepted(9), point(6), 6, 3).is_none());
                assert!(next_seat(head, head, ordinal, head.admission, point(n), 6, 3).is_none());
                assert!(next_seat(head, head, ordinal, admission, head.bond, 6, 3).is_none());
                seats.push(next);
                assert_eq!(active_at(&seats, accepted(8).origin), Some(next));
                assert!(owner_history(&seats, &attempts, accepted(8).origin));
                assert!(!may_assign(unit, &attempts, accepted(8).origin));
            }
            assert!(next_seat(seats[3], seats[3], 4, accepted(9), point(7), 6, 4).is_none());
            assert!(next_seat(seats[3], seats[3], 4, accepted(9), point(7), 7, 3).is_none());
            attempts[0].final_failure = Some(accepted(6));
            assert!(!may_assign(unit, &attempts, accepted(6).origin));
            assert!(may_assign(unit, &attempts, accepted(7).origin));
            let mut retry = Started { unit, start: accepted(7), owner: seats[3].admission, final_failure: None };
            assert!(owner_history(&seats, &[attempts[0], retry], accepted(8).origin));
            retry.owner = seats[2].admission;
            assert!(!owner_history(&seats, &[attempts[0], retry], accepted(8).origin));
        }
    }

    #[test]
    fn retired_attempts_and_held_bytes_reduce_the_same_remnants() {
        let cap = Work { attempts: 5, build: 30, submitted: 18, retained: 22 };
        let spent = Work { attempts: 2, build: 10, submitted: 6, retained: 7 };
        let held = Work { attempts: 1, build: 10, submitted: 6, retained: 8 };
        let exact = Work { attempts: 2, build: 10, submitted: 6, retained: 7 };
        assert_eq!(cap.check(spent, held, exact, exact), Some(()));
        for increased in
            [Work { attempts: 3, ..exact }, Work { build: 11, ..exact }, Work { submitted: 7, ..exact }, Work { retained: 8, ..exact }]
        {
            assert!(cap.check(spent, held, increased, exact).is_none());
            assert!(cap.check(spent, held, exact, increased).is_none());
        }
        assert!(cap.check(spent, Work { attempts: u32::MAX, ..held }, exact, exact).is_none());
    }

    #[test]
    fn incremental_join_excludes_relay_and_case_and_charges_only_until_check_start() {
        let rates = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 2,
            per_signature: 3,
            per_admission_byte: 2,
            per_retained_byte_daa: 2,
            per_replay_byte: 1,
            per_utxo_write: 3,
            capital_per_retained_byte: 5,
        };
        let item = Measured { signatures: 2, bytes: 4, replay: 3, writes: 1, reserved: 7, liability: 6 };
        let (cost, earned) = item.charge(rates, 101, 104).unwrap();
        assert_eq!((earned, cost.fee, cost.capital), (22, 46, 41));
        let mut total = Addition { signatures: 4, bytes: 8, replay: 6, writes: 2, reserved: 14, liability: 12, fee: 92, capital: 82 };
        total = total.debit(cost).unwrap();
        assert_eq!(total.debit(cost), Some(Addition::default()));
        assert!(total.debit(Addition { fee: 47, ..cost }).is_none());
        assert!(total.debit(Addition { liability: 7, ..cost }).is_none());
        assert!(item.charge(rates, 103, 104).is_some());
        assert!(item.charge(rates, 104, 104).is_none());
        assert!(item.charge(rates, 105, 104).is_none());
        assert!(Measured { reserved: u64::MAX, ..item }.charge(rates, 101, 104).is_none());
        assert!(Measured { liability: u64::MAX, ..item }.charge(rates, 101, 104).is_none());
    }
}
