//! Diagnostic only. The caller first authenticates the entire saved envelope
//! at its original branch. A new parent requires a fresh assignment read, not
//! replay of a signed "admissible" opening bound to a different parent.
use super::*;
use kaspa_consensus_core::palw_gc2::{attestation::AttestationError, certificate::CertificateError, court_v3::notice::Recheck};

fn publication(result: Result<(), CertificateError>) -> io::Result<Recheck> {
    match result {
        Ok(()) => Ok(Recheck::Admissible),
        Err(CertificateError::Attestation(AttestationError::OutsideReplayWindow)) => Ok(Recheck::OutsideReplayWindow),
        Err(CertificateError::Resource) => Err(pending("corrected notice verification capacity unavailable")),
        Err(_) => Err(invalid("corrected notice replay cannot establish the original certification")),
    }
}

impl VirtualStateProcessor {
    pub(crate) fn gc2_review_corrected_notice_v3(&self, tip: Hash64, at: Hash64, branch: Hash64, bytes: &[u8]) -> io::Result<Recheck> {
        let params = &self.native_redemption_params_v33;
        let profile = params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let pin = trust::current_anchor(params)?.ok_or(ErrorKind::Unsupported)?;
        self.gc2_checked_history_read_v1(|| {
            let (generation, _, view) = self.lkg_virtual_state.load_gc2_versioned();
            if view.ok_or_else(|| pending("missing corrected notice generation"))?.ledger_tip != tip {
                return Err(pending("corrected notice publication changed"));
            }
            for (from, to) in [(pin.block, branch), (branch, at), (at, tip)] {
                if from != to && !self.gc2_is_chain_ancestor_inner_checked_v1(from, to)? {
                    return Err(invalid("corrected notice leaves the retained selected history"));
                }
            }
            let original = self.palw_certificate_state_v1(branch, None)?;
            let prior = original
                .state()
                .last_point()
                .filter(|p| p.block == branch)
                .ok_or_else(|| pending("missing retained notice branch"))?;
            let contract = release(profile, prior.daa_score)?.ok_or(ErrorKind::Unsupported)?;
            if contract.activation.checkpoint != pin.digest()? {
                return Err(invalid("notice recheck changed the historical authorization"));
            }
            let notice = Notice::read(bytes, contract.activation, contract.bounds)?;
            let frame = CertificateEnvelope::read(profile, notice.certificate_bytes()).map_err(|_| invalid("invalid retained C1"))?;
            self.check_palw_historical_state_v1(&original)?;
            drop(original);
            let owner = self.palw_certificate_state_v1(at, None)?;
            let state = owner.state();
            let point = state.last_point().filter(|p| p.block == at).ok_or_else(|| pending("missing corrected notice point"))?;
            if state.gc2_selected_original_receipt(notice.claim())?.is_none_or(|row| row.original_block != notice.original())
                || frame.original() != notice.claim()
            {
                return Err(invalid("corrected notice lost the selected Original"));
            }
            let needed = state.gc2_c1_carrier_needed_v2(at, &frame)?;
            let effect = match state.gc2_selected_certification_receipt(notice.work())? {
                Some(row) if !needed && row.certificate == notice.certificate() && row.weight_le != [0; 64] => Recheck::Credited,
                None if needed => self.with_carrier_history(state, |native| {
                    kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_certificate_assignment(
                        params,
                        native,
                        state,
                        &frame,
                        |_, assignment| {
                            publication(frame.selected_publication_v1(profile, assignment, at, point.daa_score).map(|_| ()))
                        },
                    )
                })?,
                _ => return Err(invalid("corrected notice differs from selected work or credit")),
            };
            self.check_palw_historical_state_v1(&owner)?;
            self.gc2_clean_generation_v1(profile, generation)?;
            Ok(effect)
        })
    }
}

#[cfg(test)]
#[test]
fn corrected_notice_distinguishes_live_admission_from_expiry_and_incomplete_replay() {
    assert_eq!(publication(Ok(())).unwrap(), Recheck::Admissible);
    assert_eq!(
        publication(Err(CertificateError::Attestation(AttestationError::OutsideReplayWindow))).unwrap(),
        Recheck::OutsideReplayWindow
    );
    assert!(publication(Err(CertificateError::Resource)).is_err());
    assert!(publication(Err(CertificateError::Attestation(AttestationError::InvalidSignature))).is_err());
}
