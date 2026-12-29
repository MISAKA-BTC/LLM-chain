//! Diagnostic only. The caller first authenticates the entire saved envelope
//! at its original branch. A new parent requires a fresh assignment read, not
//! replay of a signed "admissible" opening bound to a different parent.
use super::*;
use kaspa_consensus_core::{
    palw_gc2::{attestation::AttestationError, certificate::CertificateError, court_v3::notice::Recheck},
    palw_state_v2::gc2_certification::SelectedCertificationReceipt,
    palw_tb1::publication::gc2::SelectedOriginalReceipt,
};

// A notice that was merely admissible can acquire a later selected credit.
// An existing credit may not disappear or change on the same history. In
// particular, falling through to a fresh replay after expiry would hide
// the original credit that still needs an explicit consensus remedy.
fn inherited(
    original: SelectedOriginalReceipt,
    credited: Option<SelectedCertificationReceipt>,
    current: Option<SelectedOriginalReceipt>,
    selected: Option<SelectedCertificationReceipt>,
) -> io::Result<()> {
    let current = current.ok_or_else(|| pending("missing corrected Original and G14 history"))?;
    if current != original || (credited.is_some() && credited != selected) {
        return Err(invalid("corrected notice changes the retained Original, G14 or selected credit"));
    }
    Ok(())
}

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
        let pin = trust::retained_notice_anchor(params)?.ok_or(ErrorKind::Unsupported)?;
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
            let receipt = original
                .state()
                .gc2_selected_original_receipt(notice.claim())?
                .ok_or_else(|| pending("missing retained Original and G14 history"))?;
            let credited = original.state().gc2_selected_certification_receipt(notice.work())?;
            if receipt.original_block != notice.original()
                || frame.original() != notice.claim()
                || credited.is_some() != notice.location().is_some()
            {
                return Err(invalid("retained notice differs from original credit basis"));
            }
            self.check_palw_historical_state_v1(&original)?;
            drop(original);
            let owner = self.palw_certificate_state_v1(at, None)?;
            let state = owner.state();
            let point = state.last_point().filter(|p| p.block == at).ok_or_else(|| pending("missing corrected notice point"))?;
            let selected = state.gc2_selected_certification_receipt(notice.work())?;
            inherited(receipt, credited, state.gc2_selected_original_receipt(notice.claim())?, selected)?;
            let needed = state.gc2_c1_carrier_needed_v2(at, &frame)?;
            let effect = match selected {
                Some(row) if !needed && row.certificate == notice.certificate() && row.weight_le != [0; 64] => Recheck::Credited(row),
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

#[cfg(test)]
#[test]
fn corrected_notice_preserves_g14_and_cannot_downgrade_a_credit_to_expired() {
    let h = Hash64::from_u64_word;
    let original =
        SelectedOriginalReceipt { execution_context: h(1), subject: h(2), original_block: h(3), g14_block: h(4), g14_approval: h(5) };
    let credit = SelectedCertificationReceipt {
        original: h(6),
        attempt: h(7),
        selection: h(8),
        certificate: h(9),
        execution_anchor: h(10),
        weight_le: [1; 64],
    };
    inherited(original, None, Some(original), None).unwrap();
    inherited(original, None, Some(original), Some(credit)).unwrap();
    inherited(original, Some(credit), Some(original), Some(credit)).unwrap();
    assert_eq!(inherited(original, None, None, None).unwrap_err().kind(), ErrorKind::WouldBlock);
    for changed in [
        SelectedOriginalReceipt { subject: h(11), ..original },
        SelectedOriginalReceipt { execution_context: h(11), ..original },
        SelectedOriginalReceipt { g14_block: h(11), ..original },
        SelectedOriginalReceipt { g14_approval: h(11), ..original },
    ] {
        assert!(inherited(original, None, Some(changed), None).is_err());
    }
    for changed in [
        None,
        Some(SelectedCertificationReceipt { weight_le: [2; 64], ..credit }),
        Some(SelectedCertificationReceipt { execution_anchor: h(11), ..credit }),
    ] {
        assert_eq!(inherited(original, Some(credit), Some(original), changed).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}
