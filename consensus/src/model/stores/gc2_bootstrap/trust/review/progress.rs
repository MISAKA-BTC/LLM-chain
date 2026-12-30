//! A reason to keep a local stop, never an authorization token. Only the
//! last attempted step is reported. A successful prior pass cannot clear a
//! later conflict, authorize publication, or substitute for a fresh replay.
use super::{Guard, Hash64, Publication, ReviewTip, invalid, io};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::model::stores::gc2_bootstrap::trust) enum Progress {
    #[default]
    AwaitReader,
    Approval,
    RecordReader,
    Originals,
    IncompleteOriginal,
    RetainedIssuer,
    PhysicalInputs,
    PhysicalPayments,
    ExternalPayments,
    PriorPayments,
    ProtectedPayments,
    AcceptedPayments,
    FinalRecheck,
    CorrectedProfile,
    SelectedHistory,
    Notices,
    PaymentBinding,
    PaymentReader,
    PaidCommitment,
    Obligations,
    Payments,
    ConsensusFault,
    Distribution,
    CertificateSet,
    ConfirmedAnchor,
    StillCredited,
    StillAdmissible,
    ExpiredOnly,
    RetainedCustody,
    MissingConflict,
    IssuerSwitch,
    Remediation,
}

impl Progress {
    fn key(self) -> &'static str {
        match self {
            Self::AwaitReader => "awaitStableReader",
            Self::Approval => "independentRecoveryApproval",
            Self::RecordReader => "independentRecoveryRecordReader",
            Self::Originals => "pinnedOriginalsAndAllCauses",
            Self::IncompleteOriginal => "unfinishedStopOriginal",
            Self::RetainedIssuer => "stoppedIssuerAndMarkerDrained",
            Self::PhysicalInputs => "bothGenerationsAndRecoveryOriginals",
            Self::PhysicalPayments => "paymentEdgesThroughStagedExport",
            Self::ExternalPayments => "externalPaymentsAtStagedExport",
            Self::PriorPayments => "externalPaymentsAtStoppedOrigin",
            Self::ProtectedPayments => "externalPaymentsAtSignedHistoryPoint",
            Self::AcceptedPayments => "externalPaymentsAtAcceptancePoint",
            Self::FinalRecheck => "finalCustodyAndGenerationRecheck",
            Self::CorrectedProfile => "correctedProfileAndVerifier",
            Self::SelectedHistory => "stableSelectedHistory",
            Self::Notices => "originalNoticeReplay",
            Self::PaymentReader | Self::PaidCommitment => "independentPaidCommitmentVerifier",
            Self::PaymentBinding => "independentPaidOriginals",
            Self::Obligations => "retainedObligationsAndExternalReservations",
            Self::Payments => "originalPaymentEdges",
            Self::ConsensusFault => "activatedConsensusFaultRule",
            Self::Distribution => "freshCorrectedDistribution",
            Self::CertificateSet => "exactStagedCertificateSet",
            Self::ConfirmedAnchor => "correctedAnchorInConfirmedHistory",
            Self::StillCredited => "correctedGenerationStillCreditsNotice",
            Self::StillAdmissible => "correctedGenerationCanAdmitNotice",
            Self::ExpiredOnly => "expiryCannotRemedyNotice",
            Self::RetainedCustody => "independentCustodyRecovery",
            Self::MissingConflict => "missingOriginalDistributionConflict",
            Self::IssuerSwitch => "independentStoppedIssuerHandoff",
            Self::Remediation => "independentPaymentAndCauseRemediation",
        }
    }
}

impl Guard {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn reviewing(&self, progress: Progress) {
        *self.review_progress.lock().unwrap_or_else(|e| e.into_inner()) = progress;
    }

    // A missing history permit invalidates selected observations, but
    // cannot supply absent local originals or a missing release reader.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn awaiting_review_reader(&self) {
        let mut step = self.review_progress.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(
            *step,
            Progress::Originals
                | Progress::IncompleteOriginal
                | Progress::PhysicalInputs
                | Progress::PaymentBinding
                | Progress::PaymentReader
        ) {
            *step = Progress::AwaitReader;
        }
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn review_status(&self) -> serde_json::Value {
        if !self.is_held() {
            return serde_json::Value::Null;
        }
        let step = match self.review.as_ref() {
            None => "explicitPinnedRecoveryRecord",
            Some(request) => match self.approval(request) {
                Err(_) => Progress::Approval.key(),
                Ok(record) => match super::payments::missing_reader(record) {
                    Some(step) => step.key(),
                    None => self.review_progress.lock().map(|v| v.key()).unwrap_or("localCustodyUnavailable"),
                },
            },
        };
        serde_json::json!({
            "requested":self.review.is_some(),
            "lastRequiredCheck":step,
            "automaticClearance":false,
            "protectionHold":true,
        })
    }
}

pub(super) fn compare(
    export: &ReviewTip,
    cut: Publication,
    check: impl FnOnce(Hash64, u64, Hash64, Hash64, Hash64, Hash64) -> io::Result<()>,
) -> io::Result<()> {
    if cut.tip != export.block {
        return Err(super::super::unavailable("the selected DB is not the corrected physical generation"));
    }
    if [export.certified_index, export.effective_order, export.secure_head, export.confirmed_head].contains(&Hash64::default()) {
        return Err(invalid("missing reviewed publication commitment"));
    }
    check(cut.tip, cut.generation, export.certified_index, export.effective_order, export.secure_head, export.confirmed_head)
}

/// Match the factory's ordinary adoption condition. A protected point
/// can be in the executed suffix without yet belonging to the confirmed
/// prefix. Even an equal anchor must be an accepted history endpoint.
pub(super) fn confirmed_anchor(
    anchor: Hash64,
    export: &ReviewTip,
    accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    confirmed_prefix(anchor, export.confirmed_head, export.secure_head, export.block, accepted)
}

pub(super) fn confirmed_prefix(
    anchor: Hash64,
    confirmed: Hash64,
    secure: Hash64,
    tip: Hash64,
    mut accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    if [anchor, confirmed, secure, tip].contains(&Hash64::default()) || !accepted(anchor, confirmed)? {
        return Err(super::super::unavailable("corrected anchor is outside confirmed history"));
    }
    super::continuity([confirmed, secure, tip], accepted)
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::local;
    use super::*;

    #[test]
    fn reopening_requires_the_protected_anchor_in_the_current_confirmed_prefix_even_after_reorg() {
        let h = Hash64::from_u64_word;
        // The protected block #3 is still selected but is ahead of confirmed #2.
        let selected = |a, b| Ok([(h(3), h(3)), (h(3), h(4)), (h(3), h(5)), (h(2), h(4)), (h(4), h(5))].contains(&(a, b)));
        assert!(confirmed_prefix(h(3), h(2), h(4), h(5), selected).is_err());
        confirmed_prefix(h(3), h(3), h(4), h(5), selected).unwrap();
        assert!(confirmed_prefix(h(3), h(3), h(4), h(6), selected).is_err());
        assert!(confirmed_prefix(h(3), Hash64::default(), h(4), h(5), |_, _| Ok(true)).is_err());
    }

    #[test]
    fn a_recovery_observation_never_clears_any_stop_or_advertises_a_publication() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let mut g = local(d.path());
        assert!(g.review_status().is_null());
        g.seal(true).unwrap();
        g.stop("lost-custody-v1", &borsh::to_vec(&g.manifest).unwrap()).unwrap();
        assert_eq!(g.review_status()["lastRequiredCheck"], "explicitPinnedRecoveryRecord");
        let path = d.path().join("missing");
        g.review = Some(super::super::Request {
            adopt: None,
            network: g.manifest.network.to_string(),
            record: path.clone(),
            manifest: path.clone(),
            generation: path,
            sha256: "00".repeat(32),
            generation_sha256: "01".repeat(32),
            operator_digest: g.operator,
            paid: g.operator,
        });
        g.reviewing(Progress::Remediation);
        let status = g.review_status();
        assert_eq!(status["lastRequiredCheck"], "independentRecoveryApproval");
        assert_eq!(status["automaticClearance"], false);
        let original = borsh::to_vec(&g.manifest).unwrap();
        assert!(!g.stop("lost-custody-v1", &original).unwrap());
        assert_eq!(*g.review_progress.lock().unwrap(), Progress::Remediation);
        assert!(g.stop("conflicting-generation", &original).unwrap());
        assert_eq!(*g.review_progress.lock().unwrap(), Progress::Originals);
        assert!(g.permit().is_err());
    }

    #[test]
    fn staged_review_compares_all_four_roots_on_the_exact_owner_cut() {
        use kaspa_consensus_core::api::Gc2ReviewedMaterialsV3;
        let h = Hash64::from_u64_word;
        let mut export = ReviewTip {
            block: h(2),
            timestamp: 1,
            daa: 1,
            blue: 1,
            utxo: h(3),
            evm: h(4),
            inner: h(5),
            palw: h(6),
            liabilities: h(7),
            materials: Gc2ReviewedMaterialsV3 { root: h(8), source_references: 4, required_source_pairs: 2 },
            predecessor: h(1),
            schedule: String::new(),
            certified_index: h(10),
            effective_order: h(11),
            secure_head: h(12),
            confirmed_head: h(13),
        };
        let cut = Publication { tip: h(2), generation: 9, import_epoch: 17 };
        let check = |tip, generation, index, order, secure, confirmed| {
            if (tip, generation, index, order, secure, confirmed) != (h(2), 9, h(10), h(11), h(12), h(13)) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        };
        compare(&export, cut, check).unwrap();
        let mut calls = Vec::new();
        confirmed_anchor(h(1), &export, |a, b| {
            calls.push((a, b));
            Ok(true)
        })
        .unwrap();
        assert_eq!(calls, [(h(1), h(13)), (h(13), h(12)), (h(12), h(2))]);
        for failed in calls {
            assert!(confirmed_anchor(h(1), &export, |a, b| Ok((a, b) != failed)).is_err());
        }
        assert!(confirmed_anchor(h(13), &export, |a, b| Ok(a != b)).is_err());
        assert_eq!(
            confirmed_anchor(h(1), &export, |_, _| Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert!(compare(&export, Publication { tip: h(3), ..cut }, check).is_err());
        assert!(compare(&export, Publication { generation: 10, ..cut }, check).is_err());
        export.secure_head = h(11);
        assert!(compare(&export, cut, check).is_err());
        export.secure_head = h(12);
        export.certified_index = Hash64::default();
        assert!(compare(&export, cut, check).is_err());
    }
}
