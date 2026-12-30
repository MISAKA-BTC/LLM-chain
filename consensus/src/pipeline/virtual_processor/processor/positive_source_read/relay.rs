//! Operate on the exact committed history already replayed for the payment.
//! An arbitrary reservation, archived body, or operator input is insufficient.
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::{check_case_relay_continuation_account_v2, native_assignment_outpoint_v2},
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialViewV2,
    palw_positive_funding_relay_v2::funding_relay_carrier_matches_v2,
    palw_positive_source_read_v2::CaseRelayPairV2,
    palw_state_v2::{NativeCommittedAssignedCaseV2, PalwChainStateV2},
};
use misaka_palw_positive_contract::{
    assignment::{funding_relay::RelayFundingPurposeV2, journal::AssignmentJournalRecordViewV2},
    rows::{NativeHash64, NativeOutpoint, NativeRowValue},
};

impl VirtualStateProcessor {
    fn source_relay_pair_v2(
        &self,
        state: &PalwChainStateV2,
        point: NativeOutpoint,
        parent: Hash64,
        now: u64,
        pending: bool,
    ) -> Result<CaseRelayPairV2, E> {
        let rows = PositiveRowsV2::new(state);
        let purpose = RelayFundingPurposeV2::CaseC;
        let get = |key| rows.read(key).map_err(|_| E::Binding)?.map(|r| r.body).ok_or(E::Missing);
        let NativeRowBody::FundingRelayAuthorization(auth) = get(NativeRowKey::FundingRelayAuthorization { funding: point, purpose })?
        else {
            return Err(E::Binding);
        };
        let NativeRowBody::FundingRelayCustody(custody) = get(NativeRowKey::FundingRelayCustody { funding: point, purpose })? else {
            return Err(E::Binding);
        };
        custody.check_pair(&auth).map_err(|_| E::Binding)?;
        if custody.binding.is_none() != pending || auth.origin.accepted_daa > now {
            return Err(E::Binding);
        }
        let fees = if pending {
            if now >= auth.terms.funding_admission_before_daa || !custody.pending_slot_occupied(&auth, now).map_err(|_| E::Binding)? {
                return Err(E::Deadline);
            }
            // Same acceptance, original scope, physical custody, fee and
            // signature replay as the real spend preview.
            let replay = self
                .check_pending_funding_relay_archive_v2(parent, now, state, purpose, point, |terms| terms == &auth.terms)
                .map_err(|_| E::Unavailable)?
                .ok_or(E::Missing)?;
            if replay.selected_parent != parent || replay.reservation != custody.reservation || replay.physical != auth.physical {
                return Err(E::Binding);
            }
            replay.fees
        } else {
            // Binding was checked by the complete selected Case replay.
            // The archived partition cannot be inferred from the quoted fee.
            let body = custody.registration_body(&auth);
            self.palw_state_v2_store
                .read()
                .check_funding_relay_archive_v2(&auth, |payload| funding_relay_carrier_matches_v2(&body, payload))
                .map_err(|_| E::Unavailable)?
        };
        Ok((auth, custody, fees))
    }

    pub(super) fn source_relay_page_v2(
        &self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        p: &PositiveSourcePaymentV2,
        now: u64,
        pending: Option<TransactionOutpoint>,
        offset: usize,
    ) -> Result<CaseRelayPageV2, E> {
        let scratch = (8 * size_of::<NativeRowValue>() + size_of::<CaseRelayPairV2>() * 2) as u64;
        let _lease = reserve_native_requests_v1(scratch).map_err(|_| E::Budget)?.ok_or(E::Budget)?;
        let rows = PositiveRowsV2::new(state);
        let get = |key| rows.read(key).map_err(|_| E::Binding)?.map(|r| r.body).ok_or(E::Missing);
        let NativeRowBody::Case(case) = get(NativeRowKey::Case(p.request.case))? else { return Err(E::Binding) };
        let NativeRowBody::Funding(funding) = get(NativeRowKey::Funding(case.case))? else { return Err(E::Binding) };
        let a = backing.assignment();
        let current = funding.current_outpoint.ok_or(E::Missing)?;
        if p.assignment != a.id() || p.result != case.result || Some(native_assignment_outpoint_v2(current)) != p.current {
            return Err(E::Binding);
        }
        let raw = backing.open_raw();
        let record = AssignmentJournalRecordViewV2::decode(raw, backing.material().native_assignment_journal_storage_limit_v2())
            .map_err(|_| E::Binding)?;
        let NativeRowBody::AssignmentJournalFrame(frame) =
            get(NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 })?
        else {
            return Err(E::Binding);
        };
        let (open, _) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, &frame, &record).map_err(|_| E::Binding)?;
        let relay = open.relay_open().ok_or(E::UnsupportedSource)?;
        let bound = self.source_relay_pair_v2(state, current, backing.parent(), now, false)?;
        relay.check_case_predecessor_v2(a, &case, &funding, &bound.0, &bound.1).map_err(|_| E::Binding)?;
        let pending = if let Some(point) = pending {
            if point.index != 1 || Some(point) == p.current || point == p.original {
                return Err(E::Binding);
            }
            let native = NativeOutpoint { transaction: NativeHash64(point.transaction_id.as_bytes()), index: point.index };
            let pair = self.source_relay_pair_v2(state, native, backing.parent(), now, true)?;
            check_case_relay_continuation_account_v2(&pair.0.terms, a, &funding, pair.0.origin).map_err(|_| E::Binding)?;
            Some(pair)
        } else {
            None
        };
        if backing.records().first().is_none_or(|r| r.carriage().origin() != funding.funding_origin) {
            return Err(E::Binding);
        }
        CaseRelayPageV2::project(offset, |out| {
            borsh::to_writer(&mut *out, &(a, &case, &funding, &bound, &pending, raw))?;
            // The same op12 discriminator as replay_assigned_court_and_sources_v2.
            for r in backing.records().iter().skip(1) {
                let c = r.carriage();
                if c.transaction().payload.get(7) == Some(&12) {
                    borsh::to_writer(&mut *out, &c.origin())?;
                }
            }
            Ok(())
        })
    }
}
