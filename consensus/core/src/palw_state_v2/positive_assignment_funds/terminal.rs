//! RFC-0010 §11. Deterministic monetary checks on the writer's selected
//! originals. This module has no decoder, activation switch or signing API.
//! The legacy Op12 verifier must never infer closure from an empty receipt list.
use super::*;
mod accounts;
mod initial;
use initial::Journal;
mod archive;
pub use archive::NativeAssignmentFullHistoryV2;
pub(super) mod batch;
pub(super) mod metadata;
mod posting;
mod prior;
pub(super) mod record;
mod reservation;
use crate::palw_native_settlement_v1::conditional;
use crate::palw_positive_assignment_funds_v2::{AssignmentFeeScheduleV2, relay_origin_precedes_v2 as precedes};
use misaka_palw_positive_contract::rows::BalanceLeg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FixedTariff {
    pub base: u64,
    pub per_signature: u64,
    pub per_byte: u64,
    pub per_replay_byte: u64,
    pub per_utxo: u64,
    pub per_retained_byte_daa: u64,
}

impl From<&AssignmentFeeScheduleV2> for FixedTariff {
    fn from(s: &AssignmentFeeScheduleV2) -> Self {
        Self {
            base: s.admission,
            per_signature: s.per_signature,
            per_byte: s.per_admission_byte,
            per_replay_byte: s.per_replay_byte,
            per_utxo: s.per_utxo_write,
            per_retained_byte_daa: s.per_retained_byte_daa,
        }
    }
}

impl FixedTariff {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fees(
        &self,
        signatures: u64,
        bytes: u64,
        retained: u64,
        replay: u64,
        writes: u64,
        accepted: u64,
        check_at: u64,
    ) -> Option<(u64, u64)> {
        if accepted >= check_at
            || bytes == 0
            || retained == 0
            || [self.base, self.per_signature, self.per_byte, self.per_replay_byte, self.per_utxo, self.per_retained_byte_daa]
                .iter()
                .any(|n| *n == 0 || *n == u64::MAX)
        {
            return None;
        }
        self.price(signatures, bytes, replay, writes, retained, check_at.checked_sub(accepted)?)
    }

    // The earlier contract quotes a possibly larger retained extent and
    // duration. Keep those inputs separate even when using the same arithmetic.
    fn price(&self, signatures: u64, admission: u64, replay: u64, writes: u64, retained: u64, duration: u64) -> Option<(u64, u64)> {
        let fee = self
            .base
            .checked_add(signatures.checked_mul(self.per_signature)?)?
            .checked_add(admission.checked_mul(self.per_byte)?)?
            .checked_add(replay.checked_mul(self.per_replay_byte)?)?
            .checked_add(writes.checked_mul(self.per_utxo)?)?;
        let retention = retained.checked_mul(duration)?.checked_mul(self.per_retained_byte_daa)?;
        fee.checked_add(retention)?;
        Some((fee, retention))
    }
}

pub(crate) fn fixed_fees(
    schedule: &AssignmentFeeScheduleV2,
    usage: &crate::palw_positive_assignment_funds_v2::AssignmentPhysicalUsageV2,
    duration: u64,
) -> Option<u64> {
    let (a, b) = FixedTariff::from(schedule).price(
        usage.signatures,
        usage.admission_bytes,
        usage.replay_bytes,
        usage.utxo_writes,
        usage.retained_bytes,
        duration,
    )?;
    a.checked_add(b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(super) struct Window {
    pub check_at: u64,
    pub refund_at: u64,
    pub refund_before: u64,
}
impl Window {
    pub(super) fn new(
        retention: u64,
        refund_before: u64,
        refund_window: u64,
        check_window: u64,
        reserve_until: u64,
        last_liability: u64,
        last_claim: u64,
    ) -> Option<Self> {
        let refund_at = refund_before.checked_sub(refund_window)?;
        let check_at = refund_at.checked_sub(check_window)?;
        (refund_window > 0
            && check_window > 0
            && refund_before <= reserve_until
            && retention == refund_at
            && last_liability <= refund_at
            && last_claim.checked_add(1)? <= refund_at)
            .then_some(Self { check_at, refund_at, refund_before })
    }
}

// A missing prefix is unavailable, never a negative completion. Absence
// below means an authenticated complete prefix through the original cutoff.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ServiceEnd {
    Supplied(AcceptedMaterial),
    NotProvided(AcceptedMaterial),
    Pending,
    Unavailable,
}

/// A part from the selected, authenticated re-presentation journal. Keep
/// the billable manifest and signed split order independent of transport.
#[derive(Clone, Copy)]
pub(super) struct Part<'a> {
    pub source: NativeOutpoint,
    pub manifest: Digest,
    pub anchor: misaka_palw_positive_contract::rows::NativeHash64,
    pub index: u32,
    pub bytes: &'a [u8],
    pub accepted: AcceptedMaterial,
}

impl Window {
    pub(super) fn presentation(
        self,
        source: NativeOutpoint,
        manifest: Digest,
        before: misaka_palw_positive_contract::rows::AcceptedOrigin,
        first: misaka_palw_positive_contract::rows::AcceptedOrigin,
        expected: &[&[u8]],
        parts: &[Part<'_>],
        extent: u64,
        max_parts: u32,
    ) -> Option<AcceptedMaterial> {
        if before.accepted_daa >= self.check_at
            || first.accepted_daa < self.check_at
            || first.accepted_daa >= self.refund_at
            || !precedes(before, first)
            || parts.is_empty()
            || parts.len() != expected.len()
            || u32::try_from(parts.len()).ok()? > max_parts
            || manifest.0 == [0; 64]
        {
            return None;
        }
        let mut last = first;
        let mut used = 0u64;
        for (index, (p, want)) in parts.iter().zip(expected).enumerate() {
            let at = p.accepted.origin;
            used = used.checked_add(u64::try_from(p.bytes.len()).ok()?)?;
            if used > extent
                || p.source != source
                || p.manifest != manifest
                || p.anchor != first.accepting_block
                || p.index as usize != index
                || p.bytes.is_empty()
                || p.bytes != *want
                || p.accepted.digest.0 == [0; 64]
                || !precedes(last, at)
                || at.accepted_daa >= self.refund_at
            {
                return None;
            }
            last = at;
        }
        (used == extent).then_some(parts.last()?.accepted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(super) struct Unit {
    pub account: NativeOutpoint,
    pub purpose: u8,
    pub id: Digest,
    pub party: PrincipalId,
    pub recipient: Digest,
    pub amount: u64,
    pub proof: AcceptedMaterial,
    // Position in the reconstructed selected journal, not a DAA or arrival index.
    pub position: u64,
}

pub(super) struct Metadata<'a> {
    pub original: NativeOutpoint,
    pub provider: PrincipalId,
    pub recipient: Digest,
    pub tariff: &'a AssignmentFeeScheduleV2,
    pub signed_tariff: Digest,
    pub admission: AcceptedMaterial,
    pub admitted_position: u64,
    pub signatures: u64,
    pub bytes: u64,
    pub retained_bytes: u64,
    pub replay: u64,
    pub writes: u64,
    pub final_check: ServiceEnd,
    pub check_position: u64,
    pub fee_limit: u64,
}

impl Metadata<'_> {
    // Called only for original A and the *incremental* manifest of each J.
    // The owner of the original manifest supplies the authenticated originals,
    // including a complete-history nonperformance finding where applicable.
    pub(super) fn earned(&self, w: Window) -> Option<(Unit, Option<Unit>)> {
        self.tariff.validate().ok()?;
        if self.signed_tariff != self.tariff.id()
            || self.admission.origin.carrier_transaction != self.original.transaction
            || self.admission.digest.0 == [0; 64]
            || self.recipient.0 == [0; 64]
        {
            return None;
        }
        let (fee, retention) = FixedTariff::from(self.tariff).fees(
            self.signatures,
            self.bytes,
            self.retained_bytes,
            self.replay,
            self.writes,
            self.admission.origin.accepted_daa,
            w.check_at,
        )?;
        if fee.checked_add(retention)? > self.fee_limit {
            return None;
        }
        let charge = Unit {
            account: self.original,
            purpose: 0,
            id: self.admission.digest,
            party: self.provider,
            recipient: self.recipient,
            amount: fee,
            proof: self.admission,
            position: self.admitted_position,
        };
        let proof = match self.final_check {
            ServiceEnd::Pending | ServiceEnd::Unavailable => return None,
            ServiceEnd::NotProvided(origin)
                if origin.digest.0 != [0; 64]
                    && origin.origin.accepted_daa >= w.refund_at
                    && precedes(self.admission.origin, origin.origin)
                    && self.check_position > self.admitted_position =>
            {
                return Some((charge, None));
            }
            ServiceEnd::NotProvided(_) => return None,
            ServiceEnd::Supplied(proof) => proof,
        };
        if proof.digest.0 == [0; 64]
            || !precedes(self.admission.origin, proof.origin)
            || self.check_position <= self.admitted_position
            || !(w.check_at..w.refund_at).contains(&proof.origin.accepted_daa)
        {
            return None;
        }
        Some((charge, Some(Unit { purpose: 1, proof, amount: retention, position: self.check_position, ..charge })))
    }
}

use crate::tx::UtxoEntry;
use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2 as Purpose;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Success(Digest),
    Failure,
    Inconclusive,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(super) struct Payment {
    pub outputs: Vec<(Digest, u64)>,
    pub burned: u64,
    pub returned: u64,
}

pub(super) struct Account<'a> {
    pub assignment: AssignmentId,
    pub purpose: Purpose,
    pub original: NativeOutpoint,
    pub current: NativeOutpoint,
    pub contract: Digest,
    pub reservation: AcceptedMaterial,
    pub liability: AcceptedMaterial,
    pub owner: PrincipalId,
    pub refund: Digest,
    pub initial: u64,
    pub legs: [BalanceLeg; 4],
    pub service: &'a [Unit],
    pub burn: [u64; 4],
    pub outcome: Outcome,
    pub close: AcceptedMaterial,
}

fn follows_service(prev: &Unit, next: &Unit) -> bool {
    if prev.proof.origin == next.proof.origin {
        prev.position == next.position && (prev.purpose, prev.id.0, prev.recipient.0) < (next.purpose, next.id.0, next.recipient.0)
    } else {
        prev.position < next.position && precedes(prev.proof.origin, next.proof.origin)
    }
}

impl Account<'_> {
    // Include services paid by earlier partial transactions in the
    // original inventory, then deduct the selected payments exactly once.
    fn unpaid_service(&self) -> Option<u64> {
        let earned = self.service.iter().try_fold(0u64, |n, u| n.checked_add(u.amount))?;
        let fee = self.legs[1];
        let due = earned.checked_sub(fee.paid)?;
        (due <= fee.remaining).then_some(due)
    }

    // Derive each tranche once from its own original balance. The
    // wire outputs combine refunds, while the once markers and funding
    // rows keep the per-leg split. None of these creates a new claim.
    fn final_debits(&self) -> Option<[crate::palw_positive_assignment_funds_v2::AssignmentLegDebitV2; 4]> {
        use crate::palw_positive_assignment_funds_v2::AssignmentLegDebitV2;
        if self.outcome == Outcome::Pending || self.burn[0] != 0 || self.burn[3] != 0 {
            return None;
        }
        let unpaid = self.unpaid_service()?;
        let mut debits = [AssignmentLegDebitV2::default(); 4];
        for (i, leg) in self.legs.iter().enumerate() {
            leg.validate().ok()?;
            let paid = match i {
                0 if matches!(self.outcome, Outcome::Success(_)) => leg.remaining,
                1 => unpaid,
                _ => 0,
            };
            let burned = self.burn[i];
            let refunded = conditional::remaining(leg.remaining, paid, 0, burned)?;
            debits[i] = AssignmentLegDebitV2 { paid, burned, refunded };
        }
        Some(debits)
    }

    /// No new claims here: use the complete service inventory from closure
    /// and the immutable once index, including the pre-closure partial debits.
    fn distributions(&self, paid: &std::collections::BTreeSet<(u8, [u8; 64])>) -> Option<Payment> {
        let debits = self.final_debits()?;
        let initial = self.legs.iter().try_fold(0u64, |n, l| n.checked_add(l.initial))?;
        let remaining = self.legs.iter().try_fold(0u64, |n, l| n.checked_add(l.remaining))?;
        let burned = debits.iter().try_fold(0u64, |n, d| n.checked_add(d.burned))?;
        if self.initial != initial
            || remaining == 0
            || self.refund.0 == [0; 64]
            || self.close.digest.0 == [0; 64]
            || self.purpose != Purpose::PosterA && self.legs[0].initial != 0
        {
            return None;
        }
        let mut outputs = Vec::new();
        match self.outcome {
            Outcome::Pending => return None,
            Outcome::Success(worker) if self.purpose == Purpose::PosterA => {
                if self.legs[0].refunded != 0 || self.legs[0].burned != 0 || worker.0 == [0; 64] {
                    return None;
                }
                if debits[0].paid > 0 {
                    outputs.push((worker, debits[0].paid));
                }
            }
            Outcome::Failure | Outcome::Inconclusive if self.legs[0].paid != 0 => return None,
            _ => (),
        }
        let mut units = std::collections::BTreeSet::new();
        let mut last = None;
        let mut prior_paid = 0u64;
        for u in self.service {
            let id = (u.purpose, u.id.0);
            if u.account != self.original
                || u.proof.digest.0 == [0; 64]
                || u.id.0 == [0; 64]
                || u.recipient.0 == [0; 64]
                || u.amount == 0
                || (u.proof.origin != self.close.origin && !precedes(u.proof.origin, self.close.origin))
                || !units.insert(id)
                || last.is_some_and(|p| !follows_service(p, u))
            {
                return None;
            }
            last = Some(u);
            if paid.contains(&id) {
                prior_paid = prior_paid.checked_add(u.amount)?;
                continue;
            }
            outputs.push((u.recipient, u.amount));
        }
        if !paid.is_subset(&units) || prior_paid != self.legs[1].paid {
            return None;
        }
        let returned = debits.iter().try_fold(0u64, |n, d| n.checked_add(d.refunded))?;
        if returned != 0 {
            outputs.push((self.refund, returned))
        }
        if outputs.is_empty() || outputs.iter().try_fold(burned, |n, (_, amount)| n.checked_add(*amount))? != remaining {
            return None;
        }
        Some(Payment { outputs, burned, returned })
    }

    fn selected_account(
        &self,
        rows: &PositiveRowsV2<'_>,
        refund_before: u64,
        r: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
        custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
    ) -> Option<()> {
        use misaka_palw_positive_contract::assignment::{AssignmentRoleV2, rows::AssignmentStatusV2};
        let id = self.assignment;
        let NativeRowBody::Assignment(a) = rows.read(NativeRowKey::Assignment(id)).ok()??.body else { return None };
        a.validate_shape().ok()?;
        let t = &a.bundle.terms;
        if a.id() != id
            || r.terms.contract_anchor != t.branch_anchor
            || r.terms.contract_network != t.network
            || r.terms.contract_ruleset != t.ruleset
            || self.outcome == Outcome::Pending
            || self.refund != Digest(kaspa_hashes::blake2b_512_address_payload(&r.payer_key).as_bytes())
        {
            return None;
        }
        // The closure replay checks the approved worker bond payout in the Result
        // prefix. It can differ from the source provider's key-derived script.
        let used = match (a.status, rows.read(NativeRowKey::AssignmentUse(id)).ok()?.map(|v| v.body)) {
            (AssignmentStatusV2::Consumed { case, result }, Some(NativeRowBody::AssignmentUse(u)))
                if u.assignment == id && u.case == case && u.result == result =>
            {
                Some(u)
            }
            (AssignmentStatusV2::Cancelled | AssignmentStatusV2::ExpiredUnconsumed, None) if self.outcome == Outcome::Failure => None,
            _ => return None,
        };
        if self.purpose != Purpose::ProverJoin
            && (self.owner != t.payer || self.refund != t.refund_payload || r.terms.payer_bond != t.poster)
        {
            return None;
        }
        let zero = BalanceLeg { initial: 0, paid: 0, burned: 0, remaining: 0, refunded: 0 };
        let (original, current, initial, legs, contract, key, accepted, last) = match self.purpose {
            Purpose::PosterA => {
                let NativeRowBody::AssignmentFunding(f) = rows.read(NativeRowKey::AssignmentFunding(id)).ok()??.body else {
                    return None;
                };
                f.validate_shape().ok()?;
                if self.current == self.original {
                    crate::palw_positive_assignment_funds_v2::check_initial_assignment_relay_target_v2(
                        &r.terms,
                        &a.bundle,
                        f.original_outpoint,
                        f.initial_locked,
                        f.funding_origin.accepted_daa,
                    )
                    .ok()?;
                }
                if f.assignment != id
                    || f.funding_origin != a.origin
                    || f.authorization.refund_payload != self.refund
                    || f.reservation != a.reservation
                    || !super::settlement::retained_reservation(a.reservation, f.last_settlement, custody)
                {
                    return None;
                }
                (
                    f.original_outpoint,
                    f.current_outpoint,
                    f.initial_locked,
                    [f.worker, f.fee, f.capital, f.surplus],
                    a.bundle.id(),
                    f.payer_key,
                    f.funding_origin,
                    f.last_settlement,
                )
            }
            Purpose::CaseC => {
                let u = used?;
                let NativeRowBody::Funding(f) = rows.read(NativeRowKey::Funding(u.case)).ok()??.body else { return None };
                if self.current == self.original {
                    crate::palw_positive_assignment_funds_v2::check_bound_initial_case_relay_v2(r, &a, u.result, &f).ok()?;
                }
                let NativeRowBody::Case(case) = rows.read(NativeRowKey::Case(u.case)).ok()??.body else { return None };
                if case.result != u.result
                    || !super::settlement::retained_reservation(case.reservation, f.last_settlement, custody)
                    || f.consent.case != u.case
                    || f.funding_origin != u.origin
                    || f.consent.refund_payload != self.refund
                    || f.consent.payer != self.owner
                {
                    return None;
                }
                (
                    f.original_outpoint,
                    f.current_outpoint,
                    f.initial_locked,
                    [zero, f.fee, f.capital, f.surplus],
                    f.consent.id().0,
                    f.payer_key,
                    f.funding_origin,
                    f.last_settlement,
                )
            }
            Purpose::ProverJoin => {
                let prover = r.terms.payer_bond;
                let NativeRowBody::AssignmentProverFunding(f) =
                    rows.read(NativeRowKey::AssignmentProverFunding { assignment: id, prover }).ok()??.body
                else {
                    return None;
                };
                let NativeRowBody::AssignmentRole(role) = rows
                    .read(NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond: prover })
                    .ok()??
                    .body
                else {
                    return None;
                };
                if self.current == self.original {
                    use misaka_palw_positive_contract::assignment::funding_relay::RelayTargetV2;
                    if r.terms.target != (RelayTargetV2::InitialProver { prover, join: f.consent.id() })
                        || f.funding_origin.accepted_daa >= r.terms.funding_admission_before_daa
                    {
                        return None;
                    }
                }
                role.authenticate(&a).ok()?;
                super::successor::selected_join_capital(rows, &a, refund_before, &role, &f)?;
                (
                    f.original_outpoint,
                    f.current_outpoint,
                    f.initial_locked,
                    [zero, f.fee, f.capital, f.surplus],
                    f.consent.id(),
                    f.payer_key,
                    f.funding_origin,
                    f.last_settlement,
                )
            }
        };
        (original == self.original
            && current == Some(self.current)
            && initial == self.initial
            && legs == self.legs
            && contract == self.contract
            && key == r.payer_key
            && last.map_or(accepted, |s| s.origin) == custody.binding?.origin)
            .then_some(())
    }

    fn selected_relay(
        &self,
        state: &PalwChainStateV2,
        window: Window,
        spend: Option<(&Transaction, &[UtxoEntry])>,
    ) -> Option<(
        crate::palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2,
        [u8; misaka_palw_positive_contract::identity::SIGNATURE_BYTES],
    )> {
        use crate::palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2;
        let rows = PositiveRowsV2::new(state);
        let funding = self.current;
        let purpose = self.purpose;
        let NativeRowBody::FundingRelayAuthorization(r) =
            rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
        else {
            return None;
        };
        let NativeRowBody::FundingRelayCustody(c) = rows.read(NativeRowKey::FundingRelayCustody { funding, purpose }).ok()??.body
        else {
            return None;
        };
        c.check_pair(&r).ok()?;
        if !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
            c.retention_until_daa,
            r.policy.rollback_margin_daa,
            window.refund_at,
            Some(window.refund_before),
        ) {
            return None;
        }
        let binding = c.binding?;
        self.selected_account(&rows, window.refund_before, &r, &c)?;
        let t = r.terms;
        let amount = self.legs.iter().try_fold(0u64, |n, l| n.checked_add(l.remaining))?;
        if t.assignment != self.assignment
            || t.funding_outpoint != funding
            || t.funding_purpose != purpose
            || t.expected_amount != amount
            || t.refund_payload != self.refund
            || t.payer != self.owner
            || !precedes(binding.origin, self.close.origin)
        {
            return None;
        }
        if !relay_cursor(&r, binding, self.original, self.current, self.contract) {
            return None;
        }
        if let Some((tx, entries)) = spend
            && !conditional::locked_input(tx, entries, native_assignment_outpoint_v2(funding), binding.origin, amount, &self.refund.0)
        {
            return None;
        }
        t.authenticate_purpose(&r.payer_key, &r.purpose_signature).ok()?;
        let template =
            FundingRelaySignatureTemplateV2::new(self.assignment, native_assignment_outpoint_v2(self.current), amount, r.payer_key)
                .ok()?;
        Some((template, c.relay_signature))
    }

    /// Reopen just this cursor on the current selected parent. Other
    /// accounts may already have settled since the fixed close snapshot.
    fn check_current(
        &self,
        state: &PalwChainStateV2,
        window: Window,
        payment: &Payment,
        tx: &Transaction,
        entries: &[UtxoEntry],
        fee: u64,
    ) -> Option<()> {
        let (template, signature) = self.selected_relay(state, window, Some((tx, entries)))?;
        template.verify_spend_signature(tx, entries.first()?, &signature).ok()?;
        if tx.inputs.first()?.signature_script != template.unlock_script(&signature).ok()? {
            return None;
        }
        payment.check_outputs(tx, entries, self.refund, fee)
    }
}

impl Payment {
    fn check_outputs(&self, tx: &Transaction, entries: &[UtxoEntry], owner: Digest, fee: u64) -> Option<()> {
        let direct = if self.returned == 0 {
            self.outputs.as_slice()
        } else {
            let (last, direct) = self.outputs.split_last()?;
            if *last != (owner, self.returned) {
                return None;
            }
            direct
        };
        let mut spend = conditional::Spend::new(tx);
        for (to, value) in direct {
            spend.pay(&to.0, *value).ok()?;
        }
        let tail = spend.finish(entries.iter().map(|e| e.amount), &owner.0, self.returned, self.burned).ok()?;
        (tail.continuation.is_none() && tail.external_fee == fee).then_some(())
    }
}

/// One complete closure, reconstructed from the original two journals before
/// inspecting the requested input. A declined account must not partially
/// publish the set. Prior paid units stay attributed to their funding source.
pub(super) fn close_accounts(
    accounts: &[Account<'_>],
    issued: &[std::collections::BTreeSet<(u8, [u8; 64])>],
    window: Window,
    case: Option<NativeOutpoint>,
    joins: &[NativeOutpoint],
) -> Option<Vec<Payment>> {
    let first = accounts.first()?;
    let expected = 1usize.checked_add(usize::from(case.is_some()))?.checked_add(joins.len())?;
    if accounts.len() != expected
        || issued.len() != expected
        || first.purpose != Purpose::PosterA
        || first.close.origin.accepted_daa < window.refund_at
        || (case.is_none() && first.outcome != Outcome::Failure)
    {
        return None;
    }
    let mut payments = Vec::new();
    let mut all = std::collections::BTreeSet::new();
    let mut sources = std::collections::BTreeSet::new();
    let mut cursors = std::collections::BTreeSet::new();
    for (i, (a, prior)) in accounts.iter().zip(issued).enumerate() {
        let original = (a.original.transaction.0, a.original.index);
        let current = (a.current.transaction.0, a.current.index);
        if a.assignment != first.assignment
            || a.close != first.close
            || a.outcome != first.outcome
            || cursors.contains(&original)
            || sources.contains(&current)
            || !sources.insert(original)
            || !cursors.insert(current)
        {
            return None;
        }
        if i > 0 {
            if i == 1 && case.is_some() {
                if a.purpose != Purpose::CaseC || Some(a.original) != case || a.owner != first.owner || a.refund != first.refund {
                    return None;
                }
            } else if a.purpose != Purpose::ProverJoin || joins.get(i - 1 - usize::from(case.is_some())) != Some(&a.original) {
                return None;
            }
        }
        for u in a.service {
            if !all.insert((u.purpose, u.id.0)) {
                return None;
            }
        }
        payments.push(a.distributions(prior)?);
    }
    Some(payments)
}

type Issued = std::collections::BTreeSet<(u8, [u8; 64])>;

/// Initial history borrows the selected native originals. Only the
/// monetary owner may attach the independently authenticated close.
#[derive(Clone, Copy)]
pub(in crate::palw_state_v2) struct History<'a, Phase = AtClose<'a>> {
    prefix: &'a PalwChainStateV2,
    open: &'a crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
    journal: Journal<'a>,
    phase: Phase,
}

#[derive(Clone, Copy)]
pub(in crate::palw_state_v2) struct AtClose<'a> {
    close: AcceptedMaterial,
    context: &'a PalwBlockContextV2,
    fixed: metadata::Originals<'a>,
    crossing: Option<metadata::selection::Crossing>,
    reserved: u64,
}

// Assembled only after the selected original journals have supplied the
// outcome and account inventory. No input transaction supplies these fields.
struct Closed<'a> {
    window: Window,
    prefix: &'a PalwChainStateV2,
    consumed: Option<&'a NativeCommittedAssignedCaseV2>,
    accounts: &'a [Account<'a>],
}

fn locked_input(
    tx: &Transaction,
    n: usize,
    state: &PalwChainStateV2,
    mut purpose: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<Purpose>,
) -> Option<Purpose> {
    let mut seen = std::collections::HashSet::new();
    if n == 0 || !tx.id_is_current() || tx.inputs.len() != n {
        return None;
    }
    let first = purpose(&tx.inputs.first()?.previous_outpoint)?;
    if crate::palw_positive_assignment_funds_v2::foreign_funding_locks_v2(state, tx.inputs.iter().map(|i| i.previous_outpoint)) {
        return None;
    }
    for (i, input) in tx.inputs.iter().enumerate() {
        let p = input.previous_outpoint;
        if !seen.insert(p) || (i != 0 && purpose(&p).is_some()) {
            return None;
        }
    }
    Some(first)
}

fn matches_worker(outcome: Outcome, amount: u64, decision: Option<(Digest, u64)>) -> bool {
    match (outcome, decision) {
        (Outcome::Failure, None) => true,
        (Outcome::Success(to), Some((recipient, due))) => to == recipient && due == amount && due > 0,
        // A distinct inconclusive disposition requires its own Court original.
        _ => false,
    }
}

fn matches_disposition(outcome: Outcome, amount: u64, decision: Option<(Digest, u64)>, inconclusive: bool) -> bool {
    if inconclusive { outcome == Outcome::Inconclusive && decision.is_none() } else { matches_worker(outcome, amount, decision) }
}

#[derive(Clone, Copy)]
enum Request<'a> {
    Restore,
    Pay(&'a PalwBlockContextV2, &'a PositiveAssignmentRawActionV2),
    Detach,
    Replay(&'a NativeAcceptedCaseCarriageV2),
}

#[derive(Clone, Copy)]
struct PaymentInput<'a> {
    tx: &'a Transaction,
    entries: &'a [UtxoEntry],
    fee: u64,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
}

struct Reconciled {
    closure: record::Closure,
    pending: usize,
    payment: Option<(batch::Full, posting::Changes)>,
}

impl History<'_> {
    // This is the monetary projection of a closure, never the activation
    // predicate. An r1 receipt list (even empty) supplies no such original.
    pub(super) fn close_record(&self) -> Option<record::Closure> {
        Some(self.reconcile(self.prefix, record::Source::Cached(&[]), Request::Restore)?.closure)
    }

    /// At restart the authenticated closure originals are already in
    /// History. Reopen the one retained native debit per drained account
    /// in selected order. Publish no partial inventory on a missing row,
    /// transaction, block delta or prefix.
    pub(super) fn recover<'a>(
        &self,
        selected: &PalwChainStateV2,
        closure: &record::Closure,
        mut fetch: impl FnMut(misaka_palw_positive_contract::rows::AcceptedOrigin) -> Option<record::Spend<'a>>,
    ) -> Option<record::Recovered<'a>> {
        let mut spends = Vec::new();
        let source = record::Source::Read { records: &mut spends, fetch: &mut fetch };
        let replay = self.reconcile(selected, source, Request::Restore)?;
        (&replay.closure == closure).then_some(record::Recovered { closure: replay.closure, spends, pending: replay.pending })
    }
}

// The versioned writer, rollback and forward replay consume a retained
// native owner. A list of matching projections alone is not sufficient.
impl NativeAssignmentFullHistoryV2<'_> {
    /// Only the versioned writer may pass the original closure here. Return
    /// its one full slot and append the forward interval to the builder.
    /// No native r1 action constructs AtClose or reaches this checkpoint.
    pub(super) fn payment(
        &self,
        builder: &mut TransitionBuilder<'_>,
        selected: &PalwChainStateV2,
        ctx: &PalwBlockContextV2,
    ) -> Result<record::Posted, PalwStateV2Error> {
        let missing = || refused("full debit lacks its selected closure or carrier");
        let (history, saved) = self.retained(selected).ok_or_else(missing)?;
        let action = builder.assignment_active_raw.as_ref().ok_or_else(missing)?;
        if selected.last_point().is_none_or(|point| point.block != action.selected_parent()) {
            return Err(missing());
        }
        let replay =
            history.reconcile(&builder.state, record::Source::Cached(&saved.spends), Request::Pay(ctx, action)).ok_or_else(missing)?;
        if replay.closure != saved.closure || replay.pending != saved.pending {
            return Err(missing());
        }
        let (slot, changes) = replay.payment.ok_or_else(missing)?;
        // Use the same pre-event root and delta position captured by
        // apply_positive_assignment_raw_v2 before *any* event writes.
        // Never move the checkpoint forward to fit an intervening mutation.
        let boundary = builder.current_assignment_control_boundary_v2(slot.assignment)?;
        boundary.check_populated_data(action.transaction(), action.entries(), action.fee()).map_err(refused)?;
        let root = builder.native_reservation.state_root_v2(&builder.state).map_err(PalwStateV2Error::NativeResource)?;
        let posted = record::Posted::from_live_prefix(slot, boundary, root, builder.entries.len()).ok_or_else(missing)?;
        if !saved.closure.fits(&posted)
            || !archive::follows(posted.slot.assignment, saved.closure.close, saved.spends.last().map(|s| s.original), &posted)
        {
            return Err(missing());
        }
        changes.write_posted(builder, &posted)?;
        Ok(posted)
    }

    /// Replay in a private builder seeded from the executed prefix. Its
    /// entries start at the authenticated event boundary, never at block
    /// zero. Borrow the accepting delta instead of copying its whole prefix.
    fn redo_payment(
        &self,
        builder: &mut TransitionBuilder<'_>,
        saved: &record::Recovered<'_>,
        index: usize,
    ) -> Result<(), PalwStateV2Error> {
        let missing = || refused("terminal redo differs from the retained payment or selected prefix");
        let history = &self.history;
        let next = saved.spends.get(index).ok_or_else(missing)?;
        let paid = index.checked_add(1).ok_or_else(missing)?;
        let pending = saved.pending_after(paid).ok_or_else(missing)?;
        let before = next.carrier.prefix_state().map_err(|_| missing())?;
        if !builder.entries.is_empty()
            || &builder.state != before
            || record::next_debit(saved.spends.iter().map(|s| &s.original.boundary), before.state_root(), next.original.interval.start)
                != Some(index)
        {
            return Err(missing());
        }
        let checked = history
            .reconcile(&builder.state, record::Source::Cached(&saved.spends[..index]), Request::Replay(next.carrier))
            .ok_or_else(missing)?;
        let (slot, changes) = checked.payment.ok_or_else(missing)?;
        let range = changes.locate(&slot, next.delta).ok_or_else(missing)?;
        next.check(&slot, &range).ok_or_else(missing)?;
        if checked.closure != saved.closure || checked.pending.checked_sub(1) != Some(pending) || range != next.original.interval {
            return Err(missing());
        }
        let entries = next.delta.entries.get(range).ok_or_else(missing)?;
        // Detach independently reopens the complete paid image, including
        // this last payment, before its first inverse write. Do not run the
        // same closure and signature checks twice on that identical image.
        changes.write_verified(builder, &slot, entries, |state| state != before)?;
        self.undo_payment(builder, saved, index)
    }

    /// Remove only the final full-spend slot. Recover the forward
    /// interval from the original native block. Earlier slots must
    /// remain valid on the recovered prefix.
    fn undo_payment(
        &self,
        builder: &mut TransitionBuilder<'_>,
        saved: &record::Recovered<'_>,
        expected_index: usize,
    ) -> Result<(), PalwStateV2Error> {
        let missing = || refused("terminal undo does not recover the selected predecessor");
        let history = &self.history;
        let replay = history.reconcile(&builder.state, record::Source::Cached(&saved.spends), Request::Detach).ok_or_else(missing)?;
        let paid = saved.closure.capacity().checked_sub(replay.pending).ok_or_else(missing)?;
        if replay.closure != saved.closure || saved.pending_after(paid) != Some(replay.pending) {
            return Err(missing());
        }
        let (slot, changes) = replay.payment.ok_or_else(missing)?;
        let index = paid.checked_sub(1).ok_or_else(missing)?;
        let last = saved.spends.get(index).ok_or_else(missing)?;
        // Closed::replay has just located and checked this exact slot,
        // interval and pre-event root against the same retained carrier.
        // Changes::undo checks the inverse against each forward entry.
        let entries = last.delta.entries.get(last.original.interval.clone()).ok_or_else(missing)?;
        if index != expected_index || builder.entries.as_slice() != entries {
            return Err(missing());
        }
        let expected = last.carrier.prefix_state().map_err(|_| missing())?;
        let pending = replay.pending.checked_add(1).ok_or_else(missing)?;
        let checkpoint = builder.try_checkpoint()?;
        let result = (|| {
            changes.undo(builder, &slot, entries)?;
            // Replay already validated this entire predecessor, including
            // earlier slots. Compare the state and its indexes, not only a root.
            if &builder.state != expected || saved.pending_after(index) != Some(pending) {
                return Err(missing());
            }
            Ok(())
        })();
        if result.is_err() {
            builder.restore(checkpoint);
        }
        result
    }
}

impl History<'_> {
    fn reconcile(&self, selected: &PalwChainStateV2, source: record::Source<'_, '_>, request: Request<'_>) -> Option<Reconciled> {
        self.with_inventory(selected, request, |closed, completed, candidate, frozen, closure| {
            // Only detach can already have reversed a suffix. Cold
            // installation and new payments still require the complete,
            // ordered original set. Never select by a supplied ordinal.
            let source = match (request, source) {
                (Request::Detach, record::Source::Cached(records)) => record::Source::Cached(records.get(..completed.len())?),
                (_, source) => source,
            };
            let prior_spends = source.open(completed)?;
            let progress = closed.replay(selected, completed, prior_spends, candidate, frozen)?;
            let payment = match request {
                Request::Pay(..) | Request::Replay(_) => {
                    let slot = progress.next?;
                    let account = closed.accounts.iter().find(|a| a.current == slot.input)?;
                    let changes = account.changes(selected, &slot)?;
                    Some((slot, changes))
                }
                Request::Detach => {
                    let slot = progress.completed.last()?;
                    let before = prior_spends.last()?.carrier.prefix_state().ok()?;
                    let account = closed.accounts.iter().find(|a| a.current == slot.input)?;
                    let changes = account.changes(before, slot)?;
                    Some((slot.clone(), changes))
                }
                Request::Restore => None,
            };
            Some(Reconciled { closure, pending: progress.pending, payment })
        })
    }

    // Both cold selection and the live writer derive the same inventory.
    // The first pass locates originals only. No returned coordinates can
    // replace reconciliation against the actual carriers in Closed::replay.
    fn with_inventory<T>(
        &self,
        selected: &PalwChainStateV2,
        request: Request<'_>,
        inspect: impl FnOnce(
            Closed<'_>,
            &[(NativeOutpoint, misaka_palw_positive_contract::rows::AcceptedOrigin)],
            Option<PaymentInput<'_>>,
            batch::Frozen,
            record::Closure,
        ) -> Option<T>,
    ) -> Option<T> {
        use crate::palw_positive_assignment_horizon_v2::AssignmentLiabilityHorizonV2;
        let rows = PositiveRowsV2::new(self.prefix);
        let rooted = rows.assignment(self.open.assignment).ok()?;
        let row = &rooted.assignment;
        let candidate = if let Request::Pay(ctx, action) = request {
            let origin = action.origin();
            if action.selected_parent() != selected.last_point()?.block
                || origin.accepting_block.0 != ctx.block.as_bytes()
                || origin.accepted_daa != ctx.daa_score
                || origin.accepted_blue_score != ctx.blue_score
                || action.rules().original_material() != Some(row.admission_material)
                || origin.event_ordinal != 0
                || action.rules().funding_relay_profile() != &self.open.funding_relay
                || crate::palw_positive_relay_signature_v2::assignment_full_request_v2(action.transaction()) != Some(row.id())
                || !precedes(self.phase.close.origin, origin)
            {
                return None;
            }
            Some(PaymentInput { tx: action.transaction(), entries: action.entries(), fee: action.fee(), origin })
        } else if let Request::Replay(carrier) = request {
            let origin = carrier.origin();
            if carrier.selected_parent() != selected.last_point()?.block
                || origin.event_ordinal != 0
                || crate::palw_positive_relay_signature_v2::assignment_full_request_v2(carrier.transaction()) != Some(row.id())
                || !precedes(self.phase.close.origin, origin)
            {
                return None;
            }
            Some(PaymentInput { tx: carrier.transaction(), entries: carrier.entries(), fee: carrier.fee(), origin })
        } else {
            None
        };
        self.open.check_row(row).ok()?;
        if self.phase.close.origin.accepting_block.0 != self.phase.context.block.as_bytes()
            || self.phase.close.origin.accepted_blue_score != self.phase.context.blue_score
            || self.phase.close.origin.accepted_daa != self.phase.context.daa_score
            || !self.open.funding_relay.requires_relay()
            || row.last_event != rooted.journal.origin
            || !precedes(rooted.journal.origin, self.phase.close.origin)
        {
            return None;
        }
        let plan = self.open.terminal_reservation_v2(self.phase.reserved, self.phase.fixed.limits)?;
        let p = &self.open.assignment_policy;
        let h = AssignmentLiabilityHorizonV2::derive(
            &row.bundle,
            &row.source_consent,
            &row.prover_consent,
            p,
            &self.open.certification_policy,
            self.open.positive_policy.max_retention_daa,
            row.origin.accepted_daa,
        )
        .ok()?;
        let window = Window::new(
            row.source_consent.budget.retention_until,
            h.refund_before_daa,
            p.refund_window_daa,
            p.check_window_daa,
            row.bundle.terms.reserve_until_daa,
            h.liability_until_daa,
            h.latest_prosecution_daa,
        )?;
        let (_, count) =
            TransitionBuilder::assignment_role_accounts_v2_at(self.prefix, row, p.max_role_candidates, p.max_prover_joins).ok()?;
        if self.phase.fixed.entries.len() != (count as usize).checked_add(1)?
            || self.phase.fixed.catalogues.len() > p.max_prover_joins as usize
            || self.phase.close.origin.accepted_daa < window.refund_at
        {
            return None;
        }
        let (funding, case_record, outcome) = match (rooted.use_row, self.journal) {
            (Some(u), Journal::Used { archive, .. }) if archive.assignment() == row && archive.material() == self.open => {
                use super::super::positive_assignment_case::{CaseEndV2, case_at_assignment_close_v2};
                let CaseEndV2::Closed { worker, inconclusive, journal, services } =
                    case_at_assignment_close_v2(self.prefix, self.phase.context, archive, self.phase.close.origin).ok()?
                else {
                    return None;
                };
                let outcome = match (&worker, inconclusive) {
                    (Some(due), false) => Outcome::Success(due.recipient),
                    (None, false) => Outcome::Failure,
                    (None, true) => Outcome::Inconclusive,
                    (Some(_), true) => return None,
                };
                if journal.case != u.case
                    || !precedes(journal.history.origin, self.phase.close.origin)
                    || !matches_disposition(
                        outcome,
                        rooted.funding.worker.initial,
                        worker.as_ref().map(|d| (d.recipient, d.amount)),
                        inconclusive,
                    )
                {
                    return None;
                }
                let NativeRowBody::Funding(f) = rows.read(NativeRowKey::Funding(u.case)).ok()??.body else { return None };
                if services.liability != f.liability || !precedes(services.finish.origin, self.phase.close.origin) {
                    return None;
                }
                (Some(f), Some(record::Case { used: u, head: journal, services, worker }), outcome)
            }
            (None, Journal::Unused { carrier: open, controls: records, .. }) => {
                NativeAssignmentRulesV2::from_original_material_data_v2(row, self.open)
                    .ok()?
                    .verify_unused_close_v2(self.prefix, row.id(), self.open, open, records)
                    .ok()?;
                (None, None, Outcome::Failure)
            }
            _ => return None,
        };
        let service = super::super::positive_assignment::inventory::closing_service_v2(
            self.prefix,
            row,
            &rooted.funding,
            self.open,
            self.journal.admissions().0,
        )
        .ok()?;
        let (provider, recipient) = (service.provider, service.recipient);
        let case = funding.as_ref().map(|f| f.original_outpoint);
        let service_end = case_record.as_ref().map(|c| c.services);
        let units = self.services(&rooted, window, funding.as_ref().zip(service_end.map(|s| s.source_units)))?;
        let accounts = self.accounts(&rooted, funding.as_ref(), outcome, &units)?;
        let closed = Closed { window, prefix: self.prefix, consumed: self.journal.case(), accounts: &accounts };
        let start = 1 + usize::from(case.is_some());
        let joined = accounts.get(start..)?;
        if joined.len() != count as usize {
            return None;
        }
        let completed = record::payments(&accounts, self.prefix, selected)?;
        // Resolve each original from the selected current R and funding
        // row. The independent journal, not the caller's account order or
        // the key order of the bond map, determines the op13 positions.
        let mut joins = Vec::new();
        joins.try_reserve_exact(joined.len()).ok()?;
        let ordered = joined.iter().enumerate().map(|(index, account)| {
            let NativeRowBody::FundingRelayAuthorization(auth) = rows
                .read(NativeRowKey::FundingRelayAuthorization { funding: account.current, purpose: Purpose::ProverJoin })
                .ok()??
                .body
            else {
                return None;
            };
            let NativeRowBody::AssignmentProverFunding(funds) =
                rows.read(NativeRowKey::AssignmentProverFunding { assignment: row.id(), prover: auth.terms.payer_bond }).ok()??.body
            else {
                return None;
            };
            // The fixed originals omit Case C. Slot zero is the poster.
            let original = self.phase.fixed.entries.get(index.checked_add(1)?)?.join?;
            if funds.current_outpoint != Some(account.current)
                || funds.original_outpoint != account.original
                || original.lease != funds.reservation
                || original.liability != funds.liability
                || original.measured.reserved > funds.consent.max_retained_bytes
            {
                return None;
            }
            let key = NativeRowKey::AssignmentRole {
                assignment: row.id(),
                role: misaka_palw_positive_contract::assignment::AssignmentRoleV2::Prover,
                bond: funds.consent.prover,
            };
            let NativeRowBody::AssignmentRole(role) = rows.read(key).ok()??.body else { return None };
            // This role may have retired. Only its actual Join admission
            // can identify the fixed unit, not another material at the same
            // transaction or a second receipt with a different digest.
            crate::palw_positive_assignment_funds_v2::check_join_owner_v2(row, &role, &funds).ok()?;
            prior::fixed_units(account.service, role.admission, provider, recipient, window)?;
            joins.push(funds.original_outpoint);
            Some(funds.funding_origin)
        });
        rows.check_assignment_projection_v2(&rooted, p, self.open.native_assignment_journal_storage_limit_v2(), ordered).ok()?;
        self.phase.fixed.reconcile(
            &accounts,
            window,
            &self.open.native_preimages.assignment_fees,
            &self.open.native_preimages.physical,
        )?;
        let payment_count = self.phase.fixed.check_selected(self, &rows, &accounts, (provider, recipient), window)?;
        let (issued, ordinals) = closed.prior_payments(
            &rooted,
            window,
            service_end.as_ref(),
            &selected.kernel_route_state_v1()?.aux,
            &completed,
            prior::Spends {
                prefix: self.prefix,
                controls: self.journal.admissions().1,
                max_payload: p.max_frame_bytes,
                remaining: payment_count,
            },
        )?;
        let payments = close_accounts(&accounts, &issued, window, case, &joins)?;
        for account in &accounts {
            let (template, signature) = account.selected_relay(self.prefix, window, None)?;
            template.verify(&signature).ok()?;
        }
        let frozen = batch::Frozen { payments, issued, ordinals, worker: provider };
        let closure = record::Closure::capture(
            row.admission_material,
            rooted.journal,
            case_record,
            window,
            &accounts,
            &frozen,
            &self.phase.fixed,
        )?;
        closure.check_terminal_plan(&plan)?;
        inspect(closed, &completed, candidate, frozen, closure)
    }
}

// Both preflight and final projection require the signed target of the
// currently selected R/R2. check_pair alone only links the two relay rows
// to each other, not to this source's original contract.
fn relay_cursor(
    r: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    binding: misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayBindingV2,
    original: NativeOutpoint,
    current: NativeOutpoint,
    contract: Digest,
) -> bool {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayTargetV2;
    if binding.original_funding != original || binding.original_contract != contract {
        return false;
    }
    let t = r.terms;
    match t.target {
        RelayTargetV2::Continuation { original_funding, predecessor, parent_spend, original_contract }
            if current != original
                && original_funding == original
                && original_contract == contract
                && parent_spend == current.transaction
                && Some(predecessor) == binding.predecessor
                && crate::palw_positive_assignment_funds_v2::check_rotation_carriers_v2(&t, r.origin).is_ok() =>
        {
            true
        }
        RelayTargetV2::Continuation { .. } => false,
        _ if current == original && binding.predecessor.is_none() => true,
        _ => false,
    }
}

fn classify_lock(
    locks: &crate::palw_positive_assignment_funds_v2::SelectedFundingV2,
    point: &crate::tx::TransactionOutpoint,
) -> Option<Purpose> {
    if locks.assignment.contains_key(point) {
        Some(Purpose::PosterA)
    } else if locks.positive_case.contains_key(point) {
        Some(Purpose::CaseC)
    } else if locks.assignment_prover.contains_key(point) {
        Some(Purpose::ProverJoin)
    } else {
        None
    }
}

impl crate::palw_positive_assignment_funds_v2::SelectedFundingV2 {
    /// Identify the sole selected source of an exact Full carrier. No
    /// signature work, no credit and no spend authorization at this stage.
    /// The caller must still open the accepted rules and the closure.
    pub fn full_relay_source_v2(
        &self,
        state: &PalwChainStateV2,
        tx: &Transaction,
        entry: &UtxoEntry,
    ) -> Result<Option<AssignmentId>, &'static str> {
        self.with_full_relay_source_v2(state, tx, entry, |a, cutoff| Ok(cutoff.map(|_| a.id())))
    }

    /// A missing pair needs the original Open to distinguish cooperative
    /// funding from lost custody. Some(cutoff) excludes the rollback tail.
    /// The reader cannot create a spend or supply its own registration.
    pub fn with_full_relay_source_v2<T>(
        &self,
        state: &PalwChainStateV2,
        tx: &Transaction,
        entry: &UtxoEntry,
        read_open: impl FnOnce(
            &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
            Option<u64>,
        ) -> Result<Option<T>, &'static str>,
    ) -> Result<Option<T>, &'static str> {
        use crate::palw_positive_relay_signature_v2::{assignment_full_request_v2, matches_relay_unlock_v2};
        let Some(id) = assignment_full_request_v2(tx) else { return Ok(None) };
        let Some(first) = tx.inputs.first() else { return Ok(None) };
        let point = first.previous_outpoint;
        if tx.version != 0
            || tx.lock_time != 0
            || tx.gas != 0
            || first.sequence != 0
            || first.sig_op_count != 1
            || self.coin_mismatch_v2(point, Some(entry))
        {
            return Ok(None);
        }
        let Some(purpose) = locked_input(tx, tx.inputs.len(), state, |p| classify_lock(self, p)) else { return Ok(None) };
        let rows = PositiveRowsV2::new(state);
        let read = |key| rows.read(key).map(|v| v.map(|v| v.body)).map_err(|_| "unreadable selected Full source");
        // The live map pins the value and index. Read the registration
        // by the spent outpoint, never a different candidate in the same R set.
        let funding = crate::palw_positive_assignment_funds_v2::point(point);
        let auth = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?;
        let custody = read(NativeRowKey::FundingRelayCustody { funding, purpose })?;
        if auth.is_none() && custody.is_none() {
            // Do not open unrelated history just because the request
            // names an arbitrary Assignment or a standalone legacy Case.
            let belongs = match purpose {
                Purpose::PosterA => self.assignment[&point].0.assignment == id,
                Purpose::ProverJoin => self.assignment_prover[&point].assignment == id,
                Purpose::CaseC => matches!(
                    read(NativeRowKey::AssignmentUse(id))?,
                    Some(NativeRowBody::AssignmentUse(u)) if u.case == self.positive_case[&point].consent.case
                ),
            };
            if !belongs {
                return Ok(None);
            }
            let Some(NativeRowBody::Assignment(a)) = read(NativeRowKey::Assignment(id))? else {
                return Err("selected Full Open missing");
            };
            return read_open(&a, None);
        }
        let (Some(NativeRowBody::FundingRelayAuthorization(r)), Some(NativeRowBody::FundingRelayCustody(c))) = (auth, custody) else {
            return Err("incomplete selected relay pair");
        };
        if r.terms.assignment != id {
            return Ok(None);
        }
        let Some(NativeRowBody::Assignment(a)) = read(NativeRowKey::Assignment(id))? else {
            return Err("selected Full Open missing");
        };
        let terms = &a.bundle.terms;
        if r.terms.funding_outpoint != funding
            || r.terms.funding_purpose != purpose
            || r.terms.expected_amount != entry.amount
            || r.terms.contract_network != terms.network
            || r.terms.contract_ruleset != terms.ruleset
            || r.terms.contract_anchor != terms.branch_anchor
        {
            return Err("selected Full registration differs from Open or coin");
        }
        let (original, last, key, reservation, contract) = match purpose {
            Purpose::PosterA => {
                let row = &self.assignment[&point].0;
                if !super::super::positive_assignment::matches_poster_open_v2(&a, row) {
                    return Err("selected Full poster differs from Open");
                }
                if funding == row.original_outpoint {
                    crate::palw_positive_assignment_funds_v2::check_initial_assignment_relay_target_v2(
                        &r.terms,
                        &a.bundle,
                        funding,
                        row.initial_locked,
                        a.origin.accepted_daa,
                    )
                    .map_err(|_| "selected Full poster differs from initial R")?;
                }
                (row.original_outpoint, row.last_settlement, &row.payer_key, row.reservation, a.bundle.id())
            }
            Purpose::CaseC => {
                use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
                let row = &self.positive_case[&point];
                let Some(NativeRowBody::AssignmentUse(used)) = read(NativeRowKey::AssignmentUse(id))? else {
                    return Err("selected Full Use missing");
                };
                let Some(NativeRowBody::Case(case)) = read(NativeRowKey::Case(used.case))? else {
                    return Err("selected Full Case missing");
                };
                if used.assignment != id
                    || used.case != row.consent.case
                    || used.origin != row.funding_origin
                    || case.result != used.result
                    || case.liability != row.liability
                    || a.status != (AssignmentStatusV2::Consumed { case: used.case, result: used.result })
                    || terms.payer != row.consent.payer
                    || terms.refund_payload != row.consent.refund_payload
                {
                    return Err("selected Full Case differs from Use or poster");
                }
                if funding == row.original_outpoint {
                    crate::palw_positive_assignment_funds_v2::check_bound_initial_case_relay_v2(&r, &a, used.result, row)
                        .map_err(|_| "selected Full Case differs from initial R")?;
                }
                (row.original_outpoint, row.last_settlement, &row.payer_key, case.reservation, row.consent.id().0)
            }
            Purpose::ProverJoin => {
                let row = &self.assignment_prover[&point];
                super::successor::check_bound_join_relay_v2(&a, row, &r, &c, None)
                    .map_err(|_| "selected Full Join differs from personal registration")?;
                (row.original_outpoint, row.last_settlement, &row.payer_key, row.reservation, row.consent.id())
            }
        };
        if purpose != Purpose::ProverJoin {
            c.check_pair(&r).map_err(|_| "mismatched selected relay pair")?;
            if r.terms.payer_bond != terms.poster || r.terms.payer != terms.payer || r.terms.refund_payload != terms.refund_payload {
                return Err("selected Full payer differs from poster");
            }
        }
        if &r.payer_key != key
            || !super::settlement::retained_reservation(reservation, last, &c)
            || c.binding.is_none_or(|b| !relay_cursor(&r, b, original, funding, contract))
        {
            return Err("selected Full relay differs from its source or reservation");
        }
        if !matches_relay_unlock_v2(&first.signature_script, &c.relay_signature, key) {
            return Ok(None);
        }
        let mut cutoff = c.retention_until_daa.checked_sub(r.policy.rollback_margin_daa).ok_or("invalid Full rollback tail")?;
        if purpose == Purpose::ProverJoin && funding != original {
            let (_, initial) = super::successor::original_join_relay(&rows, &a, &self.assignment_prover[&point], None)
                .ok_or("original Full Join registration missing or inconsistent")?;
            cutoff = cutoff.min(initial);
        }
        read_open(&a, Some(cutoff))
    }
}

fn selected_input(state: &PalwChainStateV2, tx: &Transaction, n: usize) -> Option<Purpose> {
    let locks = crate::palw_positive_assignment_funds_v2::SelectedFundingV2::read(state).ok()?;
    locked_input(tx, n, state, |point| classify_lock(&locks, point))
}

impl Closed<'_> {
    fn replay(
        &self,
        state: &PalwChainStateV2,
        completed: &[(NativeOutpoint, misaka_palw_positive_contract::rows::AcceptedOrigin)],
        prior_spends: &[record::Spend<'_>],
        candidate: Option<PaymentInput<'_>>,
        frozen: batch::Frozen,
    ) -> Option<batch::Progress> {
        let locks = crate::palw_positive_assignment_funds_v2::SelectedFundingV2::read(state).ok()?;
        let classify = |point: &crate::tx::TransactionOutpoint| classify_lock(&locks, point);
        let done: std::collections::BTreeSet<_> =
            completed.iter().map(|(original, _)| (original.transaction.0, original.index)).collect();
        let original_aux = &self.prefix.kernel_route_state_v1()?.aux;
        let current_aux = &state.kernel_route_state_v1()?.aux;
        for a in self.accounts {
            let selected = classify(&native_assignment_outpoint_v2(a.current));
            let settled = done.contains(&(a.original.transaction.0, a.original.index));
            if selected != (!settled).then_some(a.purpose) {
                return None;
            }
            prior::retained_cursor(original_aux, current_aux, a.assignment, a.current, a.purpose, settled)?;
        }
        let proposed = if let Some(action) = candidate {
            let tx = action.tx;
            let kind = locked_input(tx, action.entries.len(), state, &classify)?;
            let point = tx.inputs.first()?.previous_outpoint;
            let index = self.accounts.iter().position(|v| v.purpose == kind && native_assignment_outpoint_v2(v.current) == point)?;
            if action.origin.carrier_transaction.0 != tx.id().as_bytes() {
                return None;
            }
            Some((index, action.origin))
        } else {
            None
        };
        let progress = frozen.reopen(self.accounts, completed, proposed, current_aux)?;
        // Frozen::reopen has reconstructed every slot and once marker. A
        // matching slot still cannot substitute for the accepted transaction.
        let mut previous_interval = None;
        for (index, (record, spend)) in progress.completed.iter().zip(prior_spends).enumerate() {
            let prior = spend.carrier;
            let before = prior.prefix_state().ok()?;
            let previous = self.accounts.iter().find(|a| a.current == record.input)?;
            let changes = previous.changes(before, record)?;
            let range = changes.locate(record, spend.delta)?;
            spend.check(record, &range)?;
            if let Some((block, end)) = previous_interval {
                if block == spend.delta.point.block && range.start < end {
                    return None;
                }
            }
            previous_interval = Some((spend.delta.point.block, range.end));
            changes.check_selected(state, previous, record)?;
            // The following accepted prefix must already include this debit.
            if let Some(next) = prior_spends.get(index.checked_add(1)?) {
                if next.delta.point.block == spend.delta.point.block && next.delta != spend.delta {
                    return None;
                }
                changes.check_selected(next.carrier.prefix_state().ok()?, previous, record)?;
            }
            if prior.selected_parent() != before.last_point()?.block
                || prior.origin().event_ordinal != 0
                || prior.origin() != record.origin
                || prior.transaction().id().as_bytes() != record.origin.carrier_transaction.0
                || selected_input(before, prior.transaction(), prior.entries().len())? != previous.purpose
            {
                return None;
            }
            prior::retained_cursor(
                original_aux,
                &before.kernel_route_state_v1()?.aux,
                previous.assignment,
                previous.current,
                previous.purpose,
                false,
            )?;
            previous.check_current(before, self.window, &record.payment, prior.transaction(), prior.entries(), prior.fee())?;
        }
        if let Some(action) = candidate {
            let full = progress.next.as_ref()?;
            self.accounts[proposed?.0].check_current(state, self.window, &full.payment, action.tx, action.entries, action.fee)?;
        }
        Some(progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    fn leg(n: u64) -> BalanceLeg {
        BalanceLeg { initial: n, remaining: n, paid: 0, burned: 0, refunded: 0 }
    }

    #[test]
    fn all_account_close_requires_the_exact_decided_worker_leg() {
        let payee = Digest([4; 64]);
        let due = Some((payee, 7));
        assert!(matches_worker(Outcome::Success(payee), 7, due));
        assert!(matches_worker(Outcome::Failure, 7, None));
        assert!(!matches_worker(Outcome::Failure, 7, due));
        assert!(!matches_worker(Outcome::Success(payee), 7, None));
        assert!(!matches_worker(Outcome::Success(payee), 8, due));
        assert!(!matches_worker(Outcome::Success(Digest([3; 64])), 7, due));
        assert!(matches_disposition(Outcome::Inconclusive, 7, None, true));
        assert!(!matches_disposition(Outcome::Failure, 7, None, true));
        assert!(!matches_disposition(Outcome::Inconclusive, 7, due, true));
        assert!(!matches_disposition(Outcome::Success(payee), 7, due, true));
        assert!(!matches_disposition(Outcome::Inconclusive, 7, None, false));
        for disposition in [Outcome::Pending, Outcome::Inconclusive] {
            assert!(!matches_worker(disposition, 7, None));
            assert!(!matches_worker(disposition, 7, due));
        }
    }

    #[test]
    fn final_relay_accepts_only_one_current_lock_at_input_zero() {
        let (_, mut tx, entries, _) = fixture(&[2; PUBKEY_BYTES]);
        let source = tx.inputs[0].previous_outpoint;
        let other = tx.inputs[1].previous_outpoint;
        let mut foreign = PalwChainStateV2::genesis();
        let paid = |p: &crate::tx::TransactionOutpoint| (*p == source).then_some(Purpose::ProverJoin);
        assert_eq!(locked_input(&tx, entries.len(), &foreign, paid), Some(Purpose::ProverJoin));
        assert!(locked_input(&tx, 1, &foreign, paid).is_none());
        assert!(locked_input(&tx, 2, &foreign, |_| Some(Purpose::CaseC)).is_none());
        for point in [other, source] {
            use crate::palw_funded_escrow_v1::PalwFundedEscrowRowV1;
            let h = Hash64::from_u64_word;
            let escrow = PalwFundedEscrowRowV1::fresh_v1(h(1), h(2), point, 170, h(3), h(4), 10, 100, true).unwrap();
            foreign.funded_escrows.insert(escrow.contract_id, escrow);
            assert!(locked_input(&tx, 2, &foreign, paid).is_none());
            foreign.funded_escrows.remove(&h(1));
            assert_eq!(locked_input(&tx, 2, &foreign, paid), Some(Purpose::ProverJoin));
        }
        tx.inputs.swap(0, 1);
        tx.finalize();
        assert!(locked_input(&tx, 2, &foreign, paid).is_none());
        tx.inputs[0].previous_outpoint = source;
        tx.finalize();
        assert!(locked_input(&tx, 2, &foreign, paid).is_none());
    }

    #[test]
    fn full_payment_never_converts_contract_burn_to_a_network_fee() {
        let (row, mut tx, entries, auth) = fixture(&[2; PUBKEY_BYTES]);
        let due = auth.dues[0].recipient;
        let refund = row.authorization.refund_payload;
        let payment = Payment { outputs: vec![(due, 5), (refund, 167)], burned: 3, returned: 167 };
        tx.outputs[1].value = 167;
        tx.outputs.push(crate::tx::TransactionOutput::new(8, entries[1].script_public_key.clone()));
        payment.check_outputs(&tx, &entries, refund, 2).unwrap();
        assert!(payment.check_outputs(&tx, &entries, due, 2).is_none());
        let partial = Payment { outputs: vec![(due, 5)], burned: 3, returned: 0 };
        assert!(partial.check_outputs(&tx, &entries, refund, 2).is_none());
        assert!(payment.check_outputs(&tx, &entries, refund, 5).is_none());
        assert!(payment.check_outputs(&tx, &entries[..1], refund, 2).is_none());
        tx.outputs.swap(0, 1);
        assert!(payment.check_outputs(&tx, &entries, refund, 2).is_none());
        tx.outputs.swap(0, 1);
        tx.outputs[2].value = 5;
        assert!(payment.check_outputs(&tx, &entries, refund, 2).is_none());
        tx.outputs[2].value = 0;
        assert!(payment.check_outputs(&tx, &entries, refund, entries[1].amount).is_none());
        tx.outputs[2].value = u64::MAX;
        assert!(payment.check_outputs(&tx, &entries, refund, 2).is_none());
    }

    #[test]
    fn fixed_metadata_requires_the_original_split_and_first_selected_check_point() {
        let (row, ..) = fixture(&[3; PUBKEY_BYTES]);
        let w = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let source = row.original_outpoint;
        let before = row.funding_origin;
        let mut at = before;
        at.accepted_daa = 26;
        at.accepted_blue_score += 1;
        at.accepting_block.0[0] ^= 1;
        let manifest = row.reservation.digest;
        let part = |index: u32, bytes: &'static [u8]| {
            let mut accepted = row.reservation;
            accepted.origin = at;
            accepted.origin.event_ordinal += 1 + index;
            Part { source, manifest, anchor: at.accepting_block, index, bytes, accepted }
        };
        let parts = [part(0, b"one"), part(1, b"two")];
        let read = |items: &[Part<'_>]| w.presentation(source, manifest, before, at, &[b"one", b"two"], items, 6, 2);
        assert_eq!(read(&parts), Some(parts[1].accepted));
        assert!(read(&parts[..1]).is_none());
        assert!(read(&[parts[1], parts[0]]).is_none());
        assert!(read(&[parts[0], part(1, b"one")]).is_none());
        let mut late = parts;
        late[1].accepted.origin.accepted_daa = 30;
        assert!(read(&late).is_none());
        let mut changed = parts;
        changed[0].anchor.0[0] ^= 1;
        assert!(read(&changed).is_none());
    }

    #[test]
    fn fixed_service_uses_actual_work_and_a_half_open_confirmation_window() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let w = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        assert!(Window::new(30, 40, 10, 5, 40, 30, 30).is_none());
        assert!(Window::new(30, 40, 10, 0, 40, 30, 29).is_none());
        let schedule = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 2,
            per_admission_byte: 3,
            per_retained_byte_daa: 4,
            per_replay_byte: 5,
            per_utxo_write: 6,
            capital_per_retained_byte: 7,
        };
        let mut proof = row.reservation;
        proof.origin.accepted_daa = 25;
        proof.origin.accepting_block.0[0] ^= 1;
        proof.origin.accepted_blue_score += 1;
        let mut m = Metadata {
            original: row.original_outpoint,
            provider: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            tariff: &schedule,
            signed_tariff: schedule.id(),
            admission: row.reservation,
            admitted_position: 7,
            signatures: 1,
            bytes: 2,
            retained_bytes: 2,
            replay: 3,
            writes: 4,
            final_check: ServiceEnd::Supplied(proof),
            check_position: 8,
            fee_limit: 168,
        };
        let (a, b) = m.earned(w).unwrap();
        assert_eq!((a.amount, b.unwrap().amount), (48, 120));
        m.retained_bytes = 1;
        let (same, short) = m.earned(w).unwrap();
        assert_eq!((same, short.unwrap().amount), (a, 60));
        m.retained_bytes = 0;
        assert!(m.earned(w).is_none());
        m.retained_bytes = 3;
        assert!(m.earned(w).is_none());
        m.retained_bytes = 2;
        for daa in [24, 30] {
            proof.origin.accepted_daa = daa;
            m.final_check = ServiceEnd::Supplied(proof);
            assert!(m.earned(w).is_none());
        }
        for missing in [ServiceEnd::Unavailable, ServiceEnd::Pending] {
            m.final_check = missing;
            assert!(m.earned(w).is_none());
        }
        m.final_check = ServiceEnd::NotProvided(proof);
        assert_eq!(m.earned(w), Some((a, None)));
        m.bytes = u64::MAX;
        assert!(m.earned(w).is_none());
    }

    #[test]
    fn service_order_rechecks_real_positions_even_when_amounts_and_daa_match() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let first = Unit {
            account: row.original_outpoint,
            purpose: 1,
            id: Digest([5; 64]),
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 4,
            proof: row.reservation,
            position: 3,
        };
        let same = Unit { id: Digest([6; 64]), ..first };
        assert!(follows_service(&first, &same));
        assert!(!follows_service(&same, &first));
        assert!(!follows_service(&first, &Unit { position: 4, ..same }));
        let mut next = Unit { position: 4, ..same };
        next.proof.origin.accepted_tx_ordinal += 1;
        assert!(follows_service(&first, &next));
        assert!(!follows_service(&first, &Unit { position: 3, ..next }));
        assert!(!follows_service(&next, &Unit { position: 5, ..first }));
        next.proof.origin.accepted_daa += 1;
        assert!(!follows_service(&first, &next));
    }

    #[test]
    fn closure_preserves_each_source_and_does_not_reopen_paid_units() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let w = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let mut close = row.reservation;
        close.origin.accepting_block.0[0] ^= 1;
        close.origin.accepted_blue_score += 1;
        close.origin.accepted_daa = 42; // fixed closure slot after the normal journal window
        let unit = Unit {
            account: row.original_outpoint,
            purpose: 0,
            id: Digest([9; 64]),
            party: row.authorization.payer,
            recipient: Digest([8; 64]),
            amount: 12,
            proof: row.reservation,
            position: 1,
        };
        let a = Account {
            assignment: row.assignment,
            purpose: Purpose::PosterA,
            original: row.original_outpoint,
            current: row.original_outpoint,
            contract: Digest([1; 64]),
            reservation: row.reservation,
            liability: row.liability,
            owner: row.authorization.payer,
            refund: row.authorization.refund_payload,
            initial: 100,
            legs: [leg(40), leg(20), leg(30), leg(10)],
            service: std::slice::from_ref(&unit),
            burn: [0, 0, 3, 0],
            outcome: Outcome::Failure,
            close,
        };
        let mut join = row.original_outpoint;
        join.index += 1;
        let other = Unit { account: join, id: Digest([10; 64]), amount: 2, ..unit };
        let j = Account {
            purpose: Purpose::ProverJoin,
            original: join,
            current: join,
            initial: 20,
            legs: [leg(0), leg(2), leg(18), leg(0)],
            service: std::slice::from_ref(&other),
            burn: [0; 4],
            ..a
        };
        let mut accounts = [a, j];
        let mut issued = [std::collections::BTreeSet::new(), std::collections::BTreeSet::new()];
        let mut continuation = join;
        continuation.index += 1;
        accounts[1].current = continuation;
        accounts[0].current = join;
        assert!(close_accounts(&accounts, &issued, w, None, &[join]).is_none());
        accounts[0].current = row.original_outpoint;
        accounts[1].current = join;
        let mut later = unit;
        later.proof.origin = close.origin;
        later.proof.origin.event_ordinal += 1;
        accounts[0].service = std::slice::from_ref(&later);
        assert!(close_accounts(&accounts, &issued, w, None, &[join]).is_none());
        accounts[0].service = std::slice::from_ref(&unit);
        let payments = close_accounts(&accounts, &issued, w, None, &[join]).unwrap();
        assert_eq!((payments[0].returned, payments[0].burned, payments[1].returned), (85, 3, 18));
        assert!(close_accounts(&accounts, &issued, w, None, &[]).is_none());
        for outcome in [Outcome::Inconclusive, Outcome::Pending, Outcome::Success(Digest([4; 64]))] {
            accounts[0].outcome = outcome;
            let payment = accounts[0].distributions(&issued[0]);
            match outcome {
                Outcome::Pending => assert!(payment.is_none()),
                Outcome::Success(_) => assert_eq!(payment.unwrap().returned, 45),
                _ => assert_eq!(payment.unwrap().returned, 85),
            }
        }
        issued[0].insert((unit.purpose, unit.id.0));
        assert!(accounts[0].distributions(&issued[0]).is_none());
        accounts[0].legs[1].paid = 12;
        accounts[0].legs[1].remaining = 8;
        let p = accounts[0].distributions(&issued[0]).unwrap();
        assert_eq!((p.returned, p.outputs.len()), (45, 2));
        let debits = accounts[0].final_debits().unwrap();
        assert_eq!(debits.map(|d| d.paid), [40, 0, 0, 0]);
        assert_eq!(debits.iter().map(|d| d.refunded).sum::<u64>(), 45);
        accounts[0].legs[1].paid += 1;
        accounts[0].legs[1].remaining -= 1;
        assert!(accounts[0].final_debits().is_none());
    }
}
