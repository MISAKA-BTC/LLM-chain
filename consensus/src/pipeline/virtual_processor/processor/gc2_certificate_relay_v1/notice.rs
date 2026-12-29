//! A peer supplies evidence, not the decision to stop. Reconstruct C1 at the
//! claimed selected location and pin the complete local view through replay.
use super::*;
use crate::model::stores::gc2_bootstrap::trust;
use kaspa_consensus_core::palw_gc2::court_v3::{
    notice::{self, Basis, Notice},
    registration::release,
};

mod payments;
mod recheck;

#[derive(Clone, Copy)]
enum Use {
    Submit { original: Hash64 },
    Review { cause: Hash64, branch: Hash64, position: Option<notice::Location>, paid_reference: Hash64 },
}

impl VirtualStateProcessor {
    fn notice_c1_position_v3(&self, profile: Gc2Profile, n: Notice<'_>, tip: Hash64) -> io::Result<()> {
        let (block, group, index) = n.location().ok_or_else(|| invalid("missing C1 location"))?;
        if !self.gc2_is_chain_ancestor_inner_checked_v1(block, tip)? {
            return Err(invalid("C1 not selected"));
        }
        let (source, offset, id) = self
            .acceptance_data_store
            .with_gc2_acceptance_v1(block, profile.manifest().history, |accepted| {
                let group = accepted.get(group as usize).ok_or_else(|| invalid("missing C1 acceptance group"))?;
                let entry = group.accepted_transactions.get(index as usize).ok_or_else(|| invalid("missing C1 order"))?;
                Ok::<_, Error>((group.block_hash, entry.index_within_block, entry.transaction_id))
            })
            .map_err(reader_store_io_error)??;
        let (body, _) = self
            .block_transactions_store
            .archive_transaction_with_limits_v2(source, offset, 64 << 20, 16 << 20)
            .map_err(reader_store_io_error)?
            .map_err(pending)?;
        let tx = &body.transaction;
        if tx.id() != id
            || !tx.id_is_current()
            || tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.payload.as_slice() != n.certificate_bytes()
        {
            return Err(invalid("notification does not contain the accepted C1"));
        }
        let parent = self.gc2_accepted_link_inner_checked_v1(block)?.parent();
        let before = self.palw_certificate_state_v1(parent, None)?;
        let after = self.palw_certificate_state_v1(block, None)?;
        if before.state().gc2_selected_certification_receipt(n.work())?.is_some()
            || after
                .state()
                .gc2_selected_certification_receipt(n.work())?
                .is_none_or(|r| r.certificate != n.certificate() || r.weight_le == [0; 64])
        {
            return Err(invalid("notification moved the first selected credit"));
        }
        let frame = CertificateEnvelope::read(profile, n.certificate_bytes()).map_err(|_| invalid("invalid C1"))?;
        let at = after.state().last_point().ok_or_else(|| pending("missing accepting point"))?;
        self.with_carrier_history(before.state(), |native| {
            kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_certificate_assignment(
                &self.native_redemption_params_v33,
                native,
                before.state(),
                &frame,
                |_, assignment| {
                    frame
                        .selected_publication_v1(profile, assignment, parent, at.daa_score)
                        .map(|_| ())
                        .map_err(|_| invalid("historical C1 acceptance differs"))
                },
            )
        })?;
        self.check_palw_historical_state_v1(&before)?;
        self.check_palw_historical_state_v1(&after)
    }

    pub(crate) fn gc2_submit_notice_v3(&self, original: Hash64, bytes: &[u8]) -> io::Result<bool> {
        self.gc2_validate_notice_v3(Use::Submit { original }, bytes)
    }

    pub(crate) fn gc2_review_notice_v3(
        &self,
        cause: Hash64,
        branch: Hash64,
        position: Option<notice::Location>,
        paid_reference: Hash64,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.gc2_validate_notice_v3(Use::Review { cause, branch, position, paid_reference }, bytes).map(|_| ())
    }

    fn gc2_validate_notice_v3(&self, purpose: Use, bytes: &[u8]) -> io::Result<bool> {
        let params = &self.native_redemption_params_v33;
        let profile = params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let pin = match purpose {
            Use::Submit { .. } => trust::current_anchor(params)?,
            Use::Review { .. } => trust::retained_notice_anchor(params)?,
        }
        .ok_or(ErrorKind::Unsupported)?;
        let (verified, observed) = self.gc2_checked_history_read_v1(|| {
            let (generation, _, publication) = self.lkg_virtual_state.load_gc2_versioned();
            let current = publication.ok_or_else(|| pending("missing GC2 ledger"))?.ledger_tip;
            let tip = match purpose {
                Use::Submit { .. } => current,
                Use::Review { branch, .. } => {
                    if branch != current && !self.gc2_is_chain_ancestor_inner_checked_v1(branch, current)? {
                        return Err(invalid("retained notice branch is no longer selected"));
                    }
                    branch
                }
            };
            let owner = self.palw_certificate_state_v1(tip, None)?;
            let state = owner.state();
            let at = state.last_point().ok_or_else(|| pending("missing GC2 selected point"))?;
            let contract = release(profile, at.daa_score)?.ok_or(ErrorKind::Unsupported)?;
            if pin.digest()? != contract.activation.checkpoint
                || at.block != tip
                || !self.gc2_is_chain_ancestor_inner_checked_v1(pin.block, tip)?
            {
                return Err(invalid("notification crosses the fixed checkpoint"));
            }
            let n = Notice::read(bytes, contract.activation, contract.bounds)?;
            if let Use::Submit { original } = purpose
                && n.original() != original
            {
                return Err(invalid("notification Original locator differs"));
            }
            let mut proof = Vec::new();
            let basis = match (n.basis(), n.location()) {
                (0, Some(included)) => {
                    self.notice_c1_position_v3(profile, n, pin.block)?;
                    let anchor = self.palw_certificate_state_v1(pin.block, None)?;
                    let paid = anchor
                        .state()
                        .gc2_selected_certification_receipt(n.work())?
                        .filter(|r| r.certificate == n.certificate() && r.weight_le != [0; 64])
                        .ok_or_else(|| invalid("checkpoint does not contain the selected credit"))?;
                    self.check_palw_historical_state_v1(&anchor)?;
                    borsh::to_writer(&mut proof, &paid)?;
                    Basis::Checkpoint { included, proof: &proof }
                }
                (1, Some(accepted)) => {
                    self.notice_c1_position_v3(profile, n, tip)?;
                    let mut cursor = accepted.0;
                    let mut links = Vec::new();
                    while cursor != pin.block {
                        if links.len() >= profile.manifest().history.max_parent_reads as usize {
                            return Err(invalid("C1 path exceeds profile"));
                        }
                        let record = self.gc2_accepted_link_inner_checked_v1(cursor)?.record();
                        if record.profile != profile.id() || record.block != cursor || record.parent == cursor {
                            return Err(invalid("notification history differs"));
                        }
                        links.push(record);
                        cursor = record.parent;
                    }
                    if links.is_empty() {
                        return Err(invalid("checkpoint C1 requires inclusion"));
                    }
                    links.reverse();
                    borsh::to_writer(&mut proof, &links)?;
                    Basis::Credited { accepted, history: &proof }
                }
                (2, None) if tip != pin.block => {
                    let record = self.gc2_accepted_link_inner_checked_v1(tip)?.record();
                    borsh::to_writer(&mut proof, &record)?;
                    Basis::Admissible { parent: tip, daa: at.daa_score, opening: &proof }
                }
                _ => return Err(invalid("notification basis or position differs")),
            };
            let verified = self.with_carrier_history(state, |native| notice::verify_selected(params, native, state, bytes, basis))?;
            self.check_palw_historical_state_v1(&owner)?;
            self.gc2_clean_generation_v1(profile, generation)?;
            Ok((verified, state.state_root()))
        })?;
        // Persist only after the final checked-history fence; import and
        // pruning conflicts must not consume the first relay on a stale view.
        // References are evidence for the hold only. They do not attest
        // external settlement or authorize lifting any local stop.
        match purpose {
            Use::Submit { .. } => trust::stop_notice(params, &verified, pin.roots.liabilities, observed),
            Use::Review { cause, branch, position, paid_reference } => {
                if verified.cause_id() != cause
                    || verified.branch() != branch
                    || verified.position() != position
                    || observed != paid_reference
                {
                    return Err(invalid("retained notice differs from the original selected observation"));
                }
                Ok(false)
            }
        }
    }
}
