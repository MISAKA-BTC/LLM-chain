//! Reconcile signed Join carriers with the complete selected roster.
//! The keys are sorted by bond. Use them only for an exact count and
//! work reservation. The journal itself supplies the retirement order.
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2 as precedes, retained_join_owner_at_use_v2},
    palw_positive_court_v2::coordinator::assignment_body::{ASSIGNMENT_BUNDLE_BYTES_V2, ASSIGNMENT_TERMS_BYTES_V2},
};
use misaka_palw_positive_contract::assignment::{AssignmentRoleV2, rows::AssignmentRoleAuthorizationV2};

pub(super) struct Walk<'a> {
    original: &'a AssignmentRow,
    order: PaymentOrder,
    previous: Option<AcceptedOrigin>,
    pub(super) remaining: u64,
}

impl Walk<'_> {
    pub(super) fn check(
        &mut self,
        header: &AssignmentJournalHeaderV2,
        body: &[u8],
        used: Option<&AssignmentUseRow>,
        read: impl FnMut(NativeRowKey) -> Option<NativeRowBody>,
    ) -> StoreResult<u64> {
        let left = self.remaining.checked_sub(1).ok_or_else(|| corrupt("more Joins than selected accounts"))?;
        let at = header.origin;
        let retired = match self.order {
            PaymentOrder::Export => left != 0,
            PaymentOrder::Reopen => self.previous.is_some(),
        };
        if self.previous.is_some_and(|p| match self.order {
            PaymentOrder::Export => !precedes(p, at),
            PaymentOrder::Reopen => !precedes(at, p),
        }) {
            return Err(corrupt("Join order differs from accepted prover tenures"));
        }
        let fee = retained_join_owner_at_use_v2(header, body, self.original, used, retired, read)
            .ok_or_else(|| corrupt("Join differs from its original role, Case position or personal funding"))?;
        self.previous = Some(at);
        self.remaining = left;
        Ok(fee)
    }
}

impl<'a> Payments<'a> {
    pub(crate) fn for_history(
        aux: &'a PositiveAuxRowsV2,
        a: &'a AssignmentRow,
        heap: u64,
        work: u64,
        order: PaymentOrder,
        frames: u64,
        material: Option<&AssignmentAdmissionMaterialV2>,
    ) -> StoreResult<Self> {
        let assignment = a.id();
        let prover = a.bundle.terms.prover;
        let mut limit = frames.checked_sub(1).ok_or_else(|| corrupt("missing Open"))?;
        if let Some(m) = material {
            let p = &m.assignment_policy;
            let extra = p.max_role_candidates.checked_sub(3).ok_or_else(|| corrupt("original roles exceed policy"))?;
            limit = limit.min(u64::from(extra.min(p.max_prover_joins)));
        }
        let initial = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: prover };
        let mut charged = 0;
        // Charge both row decodes and comparisons before exposing a
        // callback. The work budget is shared with the payment index.
        let mut count = |key: NativeRowKey, cap: u64| -> StoreResult<u64> {
            let mut prefix = key.encode();
            prefix.truncate(prefix.len() - (64 + 4));
            let mut n = 0;
            for ((table, k), raw) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
                if *table != KERNEL_AUX_TABLE || !k.starts_with(&prefix) {
                    break;
                }
                n = add(n, 1)?;
                if n > cap {
                    return Err(corrupt("selected prover rows exceed original roster"));
                }
                charged = bound(add(charged, add(2, mul(2, raw.len() as u64)?)?)?, work)?;
            }
            Ok(n)
        };
        let joins = count(NativeRowKey::AssignmentProverFunding { assignment, prover }, limit)?;
        let roles = count(initial, add(joins, 1)?)?;
        // A diagnostic visitor can inspect an isolated pre-Join journal.
        // A selected Open and every real replacement need the original role.
        if material.is_some() || roles != 0 || joins != 0 {
            if roles != add(joins, 1)? {
                return Err(corrupt("personal locks differ from selected prover count"));
            }
            charged = bound(add(charged, ASSIGNMENT_BUNDLE_BYTES_V2)?, work)?;
            let key = initial.encode();
            let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or_else(|| corrupt("missing initial prover"))?;
            let NativeRowBody::AssignmentRole(r) = decode(&key, raw)? else { return Err(corrupt("wrong initial role")) };
            if r.authorization != AssignmentRoleAuthorizationV2::Initial
                || r.origin != a.origin
                || r.bundle != a.bundle.id()
                || r.admission != a.admission_material
                || r.lease != a.reservation
                || r.funding.is_some()
                || r.retired != (joins != 0)
            {
                return Err(corrupt("initial prover differs from Open or selected replacement"));
            }
        }
        // Owner checks rederive the bundle and terms under the original
        // consent. No new signature decision is made by the archive reader.
        let hashes = 2 * ASSIGNMENT_BUNDLE_BYTES_V2 + 4 * ASSIGNMENT_TERMS_BYTES_V2;
        charged = bound(add(charged, mul(joins, hashes)?)?, work)?;
        let mut payments = Self::index(aux, a, heap, work - charged, order, material)?;
        payments.work = add(payments.work, charged)?;
        payments.joins = Some(Walk { original: a, order, previous: None, remaining: joins });
        // A diagnostic walk may not have the accepted quote. Its signed
        // ceiling is still binding, never evidence of a funded amount.
        let poster = material.map_or(a.bundle.funding.max_fee, |m| m.money.fee.min(a.bundle.funding.max_fee));
        payments.index_services(aux, a, heap, work, frames, poster)?;
        Ok(payments)
    }
}
