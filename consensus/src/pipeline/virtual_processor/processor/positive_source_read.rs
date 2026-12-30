//! Own-node source read session. Every operation checks native publication,
//! import generation, rooted Case prefix and actual unspent funding again.
mod fee;
mod relay;
use super::VirtualStateProcessor;
use crate::model::stores::utxo_set::UtxoSetStoreReader;
use kaspa_consensus_core::{
    Hash64,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_requests_v1},
    palw_positive_rows_v2::PositiveRowsV2,
    palw_positive_source_read_v2::{
        PositiveSourcePaymentV2, PositiveSourceReadBoundsV2, PositiveSourceReadErrorV2 as E, PositiveSourceReadV2,
        PositiveSourceUnitBoundsV2, PositiveSourceViewIdV2,
    },
    palw_state_v2::{NativeAssignedCaseBackingV2, NativeAssignedSourceSnapshotV2, PalwStateV2Error, replay_assigned_source_lookup_v2},
};
use kaspa_consensus_core::{palw_positive_source_read_v2::CaseRelayPageV2, tx::TransactionOutpoint};
use kaspa_database::prelude::StoreResultExt;
use misaka_palw_positive_contract::{
    identity::{RequestId, ResultId},
    messages::{MinerDataStatus, MinerResultCommit, SourceRequest},
    native::NativeRowKey,
    rows::NativeRowBody,
};
use std::sync::{Arc, atomic::Ordering};

struct NativePositiveSourceReadV2 {
    owner: Arc<VirtualStateProcessor>,
    view: PositiveSourceViewIdV2,
    import_epoch: u64,
    snapshot: NativeAssignedSourceSnapshotV2,
    _lease: NativeDemandLeaseV1,
}
impl VirtualStateProcessor {
    pub(crate) fn positive_source_duty_v2(
        self: &Arc<Self>,
        request: RequestId,
        result: ResultId,
    ) -> Result<Box<dyn PositiveSourceReadV2>, E> {
        let (read, _, _) = self.selected_source_v2(result, Some((request, None)), None, None)?.ok_or(E::Missing)?;
        read.check_current()?;
        Ok(Box::new(read))
    }

    pub(crate) fn positive_source_payment_v2(
        self: &Arc<Self>,
        request: RequestId,
        result: ResultId,
        unit: u64,
    ) -> Result<(PositiveSourceViewIdV2, PositiveSourcePaymentV2), E> {
        let (read, payment, _) = self.selected_source_v2(result, Some((request, Some(unit))), None, None)?.ok_or(E::Missing)?;
        // A receipt can be observed after the service deadline. This method
        // never returns a responder handle or permits a late response.
        read.check_selected()?;
        Ok((read.view, payment.ok_or(E::Missing)?))
    }

    pub(crate) fn positive_next_source_payment_v2(
        self: &Arc<Self>,
        parent: Hash64,
        result: ResultId,
    ) -> Result<Option<(PositiveSourceViewIdV2, PositiveSourcePaymentV2)>, E> {
        let Some((read, payment, _)) = self.selected_source_v2(result, None, Some(parent), None)? else { return Ok(None) };
        let payment = payment.ok_or(E::Missing)?;
        if !matches!(
            payment.charge,
            kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceChargeV2::Earned { payment: None, .. }
        ) {
            return Err(E::Binding);
        }
        read.check_selected()?;
        Ok(Some((read.view, payment)))
    }

    /// Read the original Open even after the last C receipt has been
    /// paid or when no Case was ever bound. No delivery handle is created.
    pub(crate) fn positive_assignment_open_page_v2(
        &self,
        parent: Hash64,
        generation: u64,
        epoch: u64,
        assignment: Hash64,
        frame: Hash64,
        offset: usize,
    ) -> Result<(u64, CaseRelayPageV2), E> {
        use kaspa_consensus_core::palw_positive_funding_relay_v2::CaseRelayOpenReplayQuoteV2;
        use misaka_palw_positive_contract::{assignment::AssignmentId, identity::Digest};
        use std::io::Write;
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Inactive)?;
        let capture = || {
            let (current, virtual_state) = self.lkg_virtual_state.load_versioned();
            if current != generation || self.positive_source_import_epoch_v2()? != epoch {
                return Err(E::StaleView);
            }
            if !self.palw_lifecycle_kind_fences.positive_court_reserved_active_at_v2(virtual_state.daa_score) {
                return Err(E::Inactive);
            }
            let (selected, state) = self.palw_v2_reader_state(params).map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
            if selected != parent
                || state.last_point().is_none_or(|p| p.block != parent)
                || self.lkg_virtual_state.load_versioned().0 != generation
                || self.positive_source_import_epoch_v2()? != epoch
            {
                return Err(E::StaleView);
            }
            Ok(state)
        };
        let state = capture()?;
        let daa = state.last_point().ok_or(E::Missing)?.daa_score;
        let _workspace =
            reserve_native_requests_v1(CaseRelayOpenReplayQuoteV2::scratch_bytes()).map_err(|_| E::Budget)?.ok_or(E::Budget)?;
        let id = AssignmentId(Digest(assignment.as_bytes()));
        let value = PositiveRowsV2::new(&state).read(NativeRowKey::Assignment(id)).map_err(|_| E::Binding)?.ok_or(E::Missing)?;
        let NativeRowBody::Assignment(row) = value.body else { return Err(E::Binding) };
        if row.id() != id || row.origin.accepted_daa > daa {
            return Err(E::Binding);
        }
        let page = self.with_assignment_open_record_v2(&state, &row, Some(frame), |_, raw| {
            CaseRelayPageV2::project(offset, |out| out.write_all(raw))
        })??;
        if capture()?.state_root() != state.state_root() {
            return Err(E::StaleView);
        }
        Ok((daa, page))
    }

    pub(crate) fn positive_source_relay_page_v2(
        self: &Arc<Self>,
        parent: Hash64,
        request: RequestId,
        result: ResultId,
        unit: u64,
        pending: Option<TransactionOutpoint>,
        offset: usize,
    ) -> Result<(PositiveSourceViewIdV2, PositiveSourcePaymentV2, CaseRelayPageV2), E> {
        let (read, payment, page) =
            self.selected_source_v2(result, Some((request, Some(unit))), Some(parent), Some((pending, offset)))?.ok_or(E::Missing)?;
        read.check_selected()?;
        Ok((read.view, payment.ok_or(E::Missing)?, page.ok_or(E::Missing)?))
    }

    fn selected_source_v2(
        self: &Arc<Self>,
        result: ResultId,
        lookup: Option<(RequestId, Option<u64>)>,
        expected_parent: Option<Hash64>,
        relay: Option<(Option<TransactionOutpoint>, usize)>,
    ) -> Result<Option<(NativePositiveSourceReadV2, Option<PositiveSourcePaymentV2>, Option<CaseRelayPageV2>)>, E> {
        let (generation, virtual_state) = self.lkg_virtual_state.load_versioned();
        let now = virtual_state.daa_score;
        if !self.palw_lifecycle_kind_fences.positive_court_reserved_active_at_v2(now) {
            return Err(E::Inactive);
        }
        let import_epoch = self.positive_source_import_epoch_v2()?;
        let lease = reserve_native_requests_v1(size_of::<NativePositiveSourceReadV2>() as u64)
            .map_err(|_| E::Unavailable)?
            .ok_or(E::Unavailable)?;
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Inactive)?;
        let (parent, state) = self.palw_v2_reader_state(params).map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
        // The reader resolves the execution tip (which may differ from
        // the DAG parent). Bind it to the captured publication generation.
        if expected_parent.is_some_and(|p| p != parent) || self.lkg_virtual_state.load_versioned().0 != generation {
            return Err(E::StaleView);
        }
        let row = PositiveRowsV2::new(&state).read(NativeRowKey::Result(result)).map_err(|_| E::Binding)?.ok_or(E::Missing)?;
        let NativeRowBody::Result(row) = row.body else { return Err(E::Binding) };
        if row.result.id() != result {
            return Err(E::Binding);
        }
        let backing = self
            .prepare_committed_case_history_v2(parent, &state, (row.result.case_id(), Some(result)))
            .map_err(|_| E::Unavailable)?
            .ok_or(E::Missing)?;
        let NativeAssignedCaseBackingV2::Committed(backing) = backing else { return Err(E::Missing) };
        let Some((snapshot, payment)) =
            replay_assigned_source_lookup_v2(&state, &backing, result, now, lookup).map_err(|error| match error {
                PalwStateV2Error::NativeResource(_) | PalwStateV2Error::NativeContextUnavailable(_) => E::Unavailable,
                _ => E::Binding,
            })?
        else {
            // Empty is about receipts only. It never releases a coin,
            // resolves a pending request or authorizes a refund.
            use kaspa_consensus_core::palw_positive_assignment_funds_v2::{
                case_funding_coin_matches_v2, native_assignment_outpoint_v2,
            };
            let coin = PositiveRowsV2::new(&state)
                .read(NativeRowKey::Funding(row.result.case_id()))
                .map_err(|_| E::Binding)?
                .ok_or(E::Missing)?;
            let NativeRowBody::Funding(funding) = coin.body else { return Err(E::Binding) };
            let point = native_assignment_outpoint_v2(funding.current_outpoint.ok_or(E::Missing)?);
            let entry =
                self.virtual_stores.read().utxo_set.get(&point).optional().map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
            if !case_funding_coin_matches_v2(&funding, point, &entry) {
                return Err(E::Unavailable);
            }
            if lookup.is_some()
                || self.positive_source_import_epoch_v2()? != import_epoch
                || self.lkg_virtual_state.load_versioned().0 != generation
            {
                return Err(E::StaleView);
            }
            return Ok(None);
        };
        let read = NativePositiveSourceReadV2 {
            owner: self.clone(),
            import_epoch,
            snapshot,
            _lease: lease,
            view: PositiveSourceViewIdV2 {
                selected_parent: parent,
                state_root: state.state_root(),
                accepted_prefix: Hash64::from_bytes(backing.pin().head.head.0),
                generation,
            },
        };
        let page = if let Some((pending, offset)) = relay {
            let p = payment.as_ref().ok_or(E::Missing)?;
            if !matches!(
                p.charge,
                kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceChargeV2::Earned { payment: None, .. }
            ) {
                return Err(E::Binding);
            }
            Some(self.source_relay_page_v2(&state, &backing, p, now, pending, offset)?)
        } else {
            None
        };
        Ok(Some((read, payment, page)))
    }

    fn positive_source_import_epoch_v2(&self) -> Result<u64, E> {
        if self.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(E::Unavailable);
        }
        let (session, stable) = self.pruning_import_status().map_err(|_| E::Unavailable)?;
        if !stable || session.active.is_some() {
            return Err(E::Unavailable);
        }
        Ok(session.epoch)
    }
}
impl NativePositiveSourceReadV2 {
    fn check_current(&self) -> Result<(), E> {
        self.check_view(true)
    }

    fn check_selected(&self) -> Result<(), E> {
        self.check_view(false)
    }

    fn check_view(&self, for_delivery: bool) -> Result<(), E> {
        let owner = &self.owner;
        let (generation, virtual_state) = owner.lkg_virtual_state.load_versioned();
        if generation != self.view.generation {
            return Err(E::StaleView);
        }
        if for_delivery && virtual_state.daa_score >= self.snapshot.bounds().cutoff {
            return Err(E::Deadline);
        }
        if owner.positive_source_import_epoch_v2()? != self.import_epoch {
            return Err(E::StaleView);
        }
        let params = owner.palw_state_params_v2.as_ref().ok_or(E::Inactive)?;
        let (parent, state) = owner.palw_v2_reader_state(params).map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
        if parent != self.view.selected_parent || state.state_root() != self.view.state_root {
            return Err(E::StaleView);
        }
        let (_, pin) = state
            .assigned_case_journal_pin_v2(self.snapshot.request().case, Some(self.snapshot.result().id()))
            .map_err(|_| E::Unavailable)?
            .ok_or(E::Missing)?;
        if pin.head.head.0 != self.view.accepted_prefix.as_bytes() {
            return Err(E::StaleView);
        }
        let entry = match self.snapshot.funding_outpoint() {
            Some(point) => owner.virtual_stores.read().utxo_set.get(&point).optional().map_err(|_| E::Unavailable)?,
            None => None,
        };
        if !self.snapshot.funding_utxo_matches(entry.as_deref()) {
            return Err(E::Unavailable);
        }
        // Recheck after all archive/UTXO reads, including an away-and-back move.
        if owner.lkg_virtual_state.load_versioned().0 != generation || owner.positive_source_import_epoch_v2()? != self.import_epoch {
            return Err(E::StaleView);
        }
        Ok(())
    }
}
impl PositiveSourceReadV2 for NativePositiveSourceReadV2 {
    fn request(&self) -> &SourceRequest {
        self.snapshot.request()
    }
    fn view_id(&self) -> PositiveSourceViewIdV2 {
        self.view
    }
    fn authorize(&self, result: &MinerResultCommit) -> Result<PositiveSourceReadBoundsV2, E> {
        self.check_current()?;
        if result != self.snapshot.result() {
            return Err(E::Binding);
        }
        Ok(self.snapshot.bounds())
    }
    fn unit_bounds(&self, unit: u64) -> Result<PositiveSourceUnitBoundsV2, E> {
        self.check_current()?;
        self.snapshot.unit(unit).map(|(bound, _)| bound)
    }
    fn status(&self, unit: u64) -> Result<MinerDataStatus, E> {
        self.check_current()?;
        self.snapshot.unit(unit).map(|(_, status)| status)
    }
}
