//! The structural row walk cannot distinguish a legacy contract from a
//! required relay whose two rows both disappeared. Only the verified Open
//! supplies this distinction and the exclusive refund end.
use super::super::{settlement, successor, terminal};
use super::*;
use crate::{
    palw_positive_assignment_funds_v2::matches_poster_open_v2,
    palw_positive_assignment_material_v2::{AssignmentAdmissionMaterialViewV2, AssignmentRelayOpenV2},
    palw_positive_funding_relay_v2::pending_funding_relay_archive_workspace_v2,
};
use misaka_palw_positive_contract::assignment::{
    funding_relay::RelayFundingPurposeV2 as Purpose,
    funding_relay_rows::{FundingRelayAuthorizationRowV2 as Authorization, FundingRelayCustodyRowV2 as Custody},
    rows::{AssignmentRow, AssignmentStatusV2},
};

fn row(aux: &PositiveAuxRowsV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    super::row(aux, key).map_err(|_| invalid())
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected live funding differs from its required Open relay")
}

impl AssignmentAdmissionMaterialViewV2<'_> {
    pub fn check_retained_relay_cursors_v2(
        &self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        heap: u64,
        work: u64,
    ) -> io::Result<u64> {
        let Some(open) = self.relay_open() else { return Ok(work) };
        let _held = pair_workspace(heap)?;
        open.retained_cursors(aux, a, self.material.assignment_policy.max_prover_joins, work)
    }
}

pub(super) fn pair_workspace(heap: u64) -> io::Result<NativeDemandLeaseV1> {
    let scratch = pending_funding_relay_archive_workspace_v2();
    if scratch > heap {
        return Err(unavailable());
    }
    reserve_native_pending_requests_v1(scratch)
        .map_err(|reason| io::Error::new(io::ErrorKind::WouldBlock, reason))?
        .ok_or_else(unavailable)
}

impl AssignmentAdmissionMaterialV2 {
    /// The settlement index already decodes each selected debit. Check the
    /// spent J at that point, even if the prover has retired. A rotations
    /// already have to cover the stronger reserve end in the structural walk.
    pub fn check_retained_join_debit_v2(
        &self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        debit: &AssignmentSettlementRow,
        heap: u64,
        work: &mut u64,
    ) -> io::Result<()> {
        if !self.funding_relay.requires_relay() || !matches!(debit.funding, AssignmentSettlementFundingV2::Prover(_)) {
            return Ok(());
        }
        let end = crate::palw_positive_assignment_funds_v2::assignment_refund_before_v2(
            a.source_consent.budget.retention_until,
            self.assignment_policy.refund_window_daa,
            a.bundle.terms.reserve_until_daa,
        )
        .ok_or_else(invalid)?;
        if self.assignment != debit.assignment {
            return Err(invalid());
        }
        let _held = pair_workspace(heap)?;
        AssignmentRelayOpenV2::spent_pair(
            aux,
            self.assignment,
            Purpose::ProverJoin,
            debit.debit,
            a.source_consent.budget.retention_until..end,
            work,
        )
    }
}

impl AssignmentRelayOpenV2 {
    // The structural walk already matches each R2 to its previous input,
    // amount, position and reservation. Only the original Open can supply
    // the exclusive upper bound, including for a since-spent continuation.
    pub(in crate::palw_state_v2) fn spent_pair(
        aux: &PositiveAuxRowsV2,
        id: AssignmentId,
        purpose: Purpose,
        funding: NativeOutpoint,
        window: std::ops::Range<u64>,
        work: &mut u64,
    ) -> io::Result<()> {
        let Some((auth, hold)) = Self::retained_pair(aux, funding, purpose, work)? else { return Ok(()) };
        hold.check_pair(&auth).map_err(|_| invalid())?;
        if hold.binding.is_none()
            || auth.terms.assignment != id
            || !crate::palw_positive_assignment_funds_v2::relay_covers_refund_v2(
                hold.covered_until_daa(&auth),
                auth.policy.rollback_margin_daa,
                window.start,
                Some(window.end),
            )
        {
            return Err(invalid());
        }
        Ok(())
    }

    // Charge both lookups even for a collected pair. A single missing
    // half never proves that the original registration was collected.
    #[inline(never)]
    fn retained_pair(
        aux: &PositiveAuxRowsV2,
        funding: NativeOutpoint,
        purpose: Purpose,
        work: &mut u64,
    ) -> io::Result<Option<(Authorization, Custody)>> {
        *work = work.checked_sub(2).ok_or_else(unavailable)?;
        let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
        let hold = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
        let (r, c) = match (aux.get(&auth), aux.get(&hold)) {
            (None, None) => return Ok(None),
            (Some(r), Some(c)) => (r, c),
            _ => return Err(invalid()),
        };
        let NativeRowBody::FundingRelayAuthorization(r) = NativeRowValue::decode(&auth.1, r).map_err(|_| invalid())?.body else {
            return Err(invalid());
        };
        let NativeRowBody::FundingRelayCustody(c) = NativeRowValue::decode(&hold.1, c).map_err(|_| invalid())?.body else {
            return Err(invalid());
        };
        Ok(Some((r, c)))
    }

    // Reopen the first undertaking when it is no longer the live coin.
    // A discharged source can still retain both rows for rollback.
    fn prior_origin(
        aux: &PositiveAuxRowsV2,
        purpose: Purpose,
        original: NativeOutpoint,
        current: Option<NativeOutpoint>,
        work: &mut u64,
    ) -> io::Result<Option<(Authorization, Custody)>> {
        if current == Some(original) {
            return Ok(None);
        }
        let pair = Self::retained_pair(aux, original, purpose, work)?;
        if pair.as_ref().is_some_and(|(_, hold)| hold.binding.is_none_or(|b| b.predecessor.is_some())) {
            return Err(invalid());
        }
        Ok(pair)
    }

    // Only a live cursor requires its current pair. Earlier rotations and
    // discharged sources remain subject to their own rollback/GC checks.
    fn live_pair(
        aux: &PositiveAuxRowsV2,
        purpose: Purpose,
        current: Option<NativeOutpoint>,
        amount: u64,
        original: NativeOutpoint,
        contract: Digest,
        work: &mut u64,
    ) -> io::Result<Option<(Authorization, Custody)>> {
        let Some(funding) = current else {
            return if amount == 0 { Ok(None) } else { Err(invalid()) };
        };
        let (auth, hold) = Self::retained_pair(aux, funding, purpose, work)?.ok_or_else(invalid)?;
        if amount == 0
            || auth.terms.expected_amount != amount
            || hold.funding_outpoint != funding
            || hold.binding.is_none_or(|b| !terminal::relay_cursor(&auth, b, original, funding, contract))
        {
            return Err(invalid());
        }
        Ok(Some((auth, hold)))
    }

    pub(in crate::palw_state_v2) fn retained_cursors(
        self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        max_joins: u32,
        mut work: u64,
    ) -> io::Result<u64> {
        if self.material != a.admission_material
            || self.refund_before > a.bundle.terms.reserve_until_daa
            || self.refund_before <= a.source_consent.budget.retention_until
        {
            return Err(invalid());
        }
        let id = a.id();
        work = work.checked_sub(1).ok_or_else(unavailable)?;
        let NativeRowBody::AssignmentFunding(f) = row(aux, NativeRowKey::AssignmentFunding(id))? else { return Err(invalid()) };
        if !matches_poster_open_v2(a, &f) {
            return Err(invalid());
        }
        if let Some((auth, hold)) = Self::live_pair(
            aux,
            Purpose::PosterA,
            f.current_outpoint,
            f.remaining().map_err(|_| invalid())?,
            f.original_outpoint,
            a.bundle.id(),
            &mut work,
        )? {
            if !settlement::poster_package(a, &f, None, &auth, &hold).map_err(|_| invalid())? {
                return Err(invalid());
            }
        }
        if matches!(a.status, AssignmentStatusV2::Consumed { .. }) {
            self.retained_case(aux, a, &mut work)?;
        }
        self.retained_joins(aux, a, max_joins, &mut work)?;
        Ok(work)
    }

    pub(in crate::palw_state_v2) fn retained_case(self, aux: &PositiveAuxRowsV2, a: &AssignmentRow, work: &mut u64) -> io::Result<()> {
        use crate::palw_positive_assignment_funds_v2::{check_bound_initial_case_relay_v2, relay_covers_refund_v2};
        let AssignmentStatusV2::Consumed { case, result } = a.status else { return Err(invalid()) };
        *work = work.checked_sub(1).ok_or_else(unavailable)?;
        let NativeRowBody::Funding(f) = row(aux, NativeRowKey::Funding(case))? else { return Err(invalid()) };
        if let Some((auth, hold)) = Self::live_pair(
            aux,
            Purpose::CaseC,
            f.current_outpoint,
            case_cursor_value_v2(&f).map_err(|_| invalid())?,
            f.original_outpoint,
            f.consent.id().0,
            work,
        )? {
            *work = work.checked_sub(1).ok_or_else(unavailable)?;
            let NativeRowBody::Case(c) = row(aux, NativeRowKey::Case(case))? else { return Err(invalid()) };
            self.check_case_predecessor_v2(a, &c, &f, &auth, &hold).map_err(|_| invalid())?;
        }
        // The structural walk checked the original reservation without
        // the Open. A longer R2 cannot extend the first payer's signature.
        if let Some((auth, hold)) = Self::prior_origin(aux, Purpose::CaseC, f.original_outpoint, f.current_outpoint, work)? {
            hold.check_pair(&auth).map_err(|_| invalid())?;
            check_bound_initial_case_relay_v2(&auth, a, result, &f).map_err(|_| invalid())?;
            if auth.payer_key != f.payer_key
                || !relay_covers_refund_v2(
                    hold.covered_until_daa(&auth),
                    auth.policy.rollback_margin_daa,
                    a.source_consent.budget.retention_until,
                    Some(self.refund_before),
                )
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(in crate::palw_state_v2) fn retained_joins(
        self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        mut left: u32,
        work: &mut u64,
    ) -> io::Result<()> {
        // Use the same assignment-local key range as the signed role census.
        // A retired provider can still have capital in its personal J.
        let id = a.id();
        let mut prefix = NativeRowKey::AssignmentProverFunding { assignment: id, prover: a.bundle.terms.prover }.encode();
        prefix.truncate(prefix.len() - (64 + 4));
        for ((table, key), raw) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            left = left.checked_sub(1).ok_or_else(invalid)?;
            *work = work.checked_sub(1).ok_or_else(unavailable)?;
            let NativeRowBody::AssignmentProverFunding(f) = NativeRowValue::decode(key, raw).map_err(|_| invalid())?.body else {
                return Err(invalid());
            };
            if let Some((auth, hold)) = Self::live_pair(
                aux,
                Purpose::ProverJoin,
                f.current_outpoint,
                f.remaining().map_err(|_| invalid())?,
                f.original_outpoint,
                f.consent.id(),
                work,
            )? {
                successor::check_bound_join_relay_v2(a, &f, &auth, &hold, Some(self.refund_before)).map_err(|_| invalid())?;
                if !settlement::retained_reservation(f.reservation, f.last_settlement, &hold) || !successor::service_lock(&f) {
                    return Err(invalid());
                }
            }
            // A longer R2 cannot repair the original personal undertaking.
            // Restore may lack a collected old pair. Full still requires
            // that original in its selected prefix before releasing J.
            if let Some((auth, hold)) = Self::prior_origin(aux, Purpose::ProverJoin, f.original_outpoint, f.current_outpoint, work)? {
                successor::check_bound_join_relay_v2(a, &f, &auth, &hold, Some(self.refund_before)).map_err(|_| invalid())?;
            }
        }
        Ok(())
    }
}
