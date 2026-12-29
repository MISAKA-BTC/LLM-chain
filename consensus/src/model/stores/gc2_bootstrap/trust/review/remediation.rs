//! Reproduce each original and inspect both protected points on the
//! installed corrected reader. Missing material and negative admission
//! are never sufficient to authorize a local or consensus restart.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::notice::Recheck;

/// Report the first failure only after visiting the other independent
/// causes. Evidence and their individual names remain on disk on every path.
fn each<T>(items: impl IntoIterator<Item = T>, mut check: impl FnMut(T) -> io::Result<()>) -> io::Result<()> {
    let mut failure = None;
    for item in items {
        if let Err(error) = check(item) {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

#[derive(Default)]
pub(super) struct Remaining {
    credited: bool,
    admissible: bool,
    expired: bool,
    custody: bool,
    missing_conflict: bool,
    conflict_pairs: usize,
}

impl Remaining {
    fn notice(&mut self, anchor: Hash64, export: Hash64, mut at: impl FnMut(Hash64) -> io::Result<Recheck>) -> io::Result<()> {
        let points = [Some(anchor), (export != anchor).then_some(export)];
        // Credit can first appear between the original notice and the
        // corrected anchor. Keep it per cause, not across unrelated notices.
        let mut anchor_credit = None;
        each(points.into_iter().flatten(), |point| {
            let observed = at(point)?;
            if anchor_credit.is_some_and(|row| observed != Recheck::Credited(row)) {
                return Err(invalid("recovery export lost or changed a credit at the corrected anchor"));
            }
            match observed {
                Recheck::Credited(row) => {
                    self.credited = true;
                    anchor_credit = Some(row);
                }
                Recheck::Admissible => self.admissible = true,
                Recheck::OutsideReplayWindow => self.expired = true,
            }
            Ok(())
        })
    }

    fn local(&mut self, cause: LocalCause) {
        match cause {
            LocalCause::LostCustody => self.custody = true,
            LocalCause::LegacyConflict => self.missing_conflict = true,
            LocalCause::ConflictPair => self.conflict_pairs += 1,
        }
    }

    // Only an independently superseded, fully retained conflict pair has
    // a positive resolution in this verifier. Expiry and non-admission are
    // never a resolution of a notice. Keep this independent of RPC labels.
    pub(super) fn resolved(&self, count: usize) -> bool {
        count != 0
            && self.conflict_pairs == count
            && !self.credited
            && !self.admissible
            && !self.expired
            && !self.custody
            && !self.missing_conflict
    }

    pub(super) fn reason(self, count: usize) -> Progress {
        if self.credited {
            Progress::StillCredited
        } else if self.admissible {
            Progress::StillAdmissible
        } else if self.expired {
            Progress::ExpiredOnly
        } else if self.custody {
            Progress::RetainedCustody
        } else if self.missing_conflict {
            Progress::MissingConflict
        } else if self.resolved(count) {
            // Only reached on the corrected reader after final custody,
            // independent payment and selected frontier rechecks. Neither
            // these local pairs nor this diagnostic can switch the owner.
            Progress::IssuerSwitch
        } else {
            Progress::Remediation
        }
    }
}

pub(super) fn recheck(
    guard: &Guard,
    approved: &Approved<'_>,
    target: ManifestV1,
    export: Hash64,
    cut: Publication,
    params: &Params,
    reader: Reader<'_>,
) -> io::Result<Remaining> {
    let native = reader.api();
    if approved.causes.is_empty() || cut.tip != export {
        return Err(super::super::unavailable("missing causes or another installed export"));
    }
    let mut remaining = Remaining::default();
    each(approved.causes, |item| {
        if let Some(id) = item.name.strip_prefix("notice-") {
            let id = id.parse::<Hash64>().map_err(|_| invalid("invalid approved notice ID"))?;
            guard.retained.review(guard, params, native, id, Some(item.original.sha256), |branch, bytes| {
                // Consume the same bounded envelope authenticated by the old
                // replay. No reopen, reconstructed witness or peer's decision.
                if branch != target.block && !native.palw_gc2_checked_ancestor_v1(branch, target.block)? {
                    return Err(invalid("recovery anchor does not cover the retained notice observation"));
                }
                if guard.corrected.is_none() {
                    return Ok(()); // the old build may only reconstruct the original
                }
                remaining.notice(target.block, export, |at| native.gc2_review_corrected_notice_v3(cut.tip, at, branch, bytes))
            })?;
        } else {
            // Re-open the actual rejected distribution or custody cause.
            // The corrected file must replace it on the independently pinned
            // channel, not just on the operator's candidate path.
            let bytes = item.original.check(&guard.evidence.join(item.name))?;
            let cause = check_local_cause(guard.manifest, item.name, &bytes)?;
            guard.stopped_origin(target)?;
            if read(&guard.source)? != target {
                return Err(super::super::unavailable("local distribution still points to the former generation"));
            }
            remaining.local(cause);
        }
        Ok(())
    })?;
    confirm_publication(cut, publication(reader)?)?;
    Ok(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credit() -> kaspa_consensus_core::palw_state_v2::gc2_certification::SelectedCertificationReceipt {
        let h = Hash64::from_u64_word;
        kaspa_consensus_core::palw_state_v2::gc2_certification::SelectedCertificationReceipt {
            original: h(1),
            attempt: h(2),
            selection: h(3),
            certificate: h(4),
            execution_anchor: h(5),
            weight_le: [1; 64],
        }
    }

    #[test]
    fn export_preserves_each_newly_credited_notice_independently() {
        let h = Hash64::from_u64_word;
        let mut changed = credit();
        changed.weight_le[0] += 1;
        let mut remaining = Remaining::default();
        for later in [Recheck::Credited(changed), Recheck::Admissible, Recheck::OutsideReplayWindow] {
            let error = remaining.notice(h(9), h(10), |at| Ok(if at == h(9) { Recheck::Credited(credit()) } else { later }));
            assert_eq!(error.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        remaining.notice(h(9), h(10), |_| Ok(Recheck::Credited(credit()))).unwrap();
        remaining.notice(h(9), h(10), |_| Ok(Recheck::OutsideReplayWindow)).unwrap();
        remaining.notice(h(9), h(10), |at| Ok(if at == h(9) { Recheck::Admissible } else { Recheck::Credited(changed) })).unwrap();
        assert_eq!(remaining.reason(1), Progress::StillCredited);
    }

    #[test]
    fn one_missing_cause_does_not_hide_other_notices_or_the_installed_tip() {
        let h = Hash64::from_u64_word;
        let mut checked = Vec::new();
        let mut unresolved = Remaining::default();
        let result = each([1, 2], |cause| {
            unresolved.notice(h(3), h(4), |at| {
                checked.push((cause, at));
                match (cause, at == h(3)) {
                    (1, true) => Err(io::ErrorKind::WouldBlock.into()),
                    (2, false) => Ok(Recheck::Credited(credit())),
                    _ => Ok(Recheck::Admissible),
                }
            })
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(checked, [(1, h(3)), (1, h(4)), (2, h(3)), (2, h(4))]);
        assert_eq!(unresolved.reason(1), Progress::StillCredited);
    }

    #[test]
    fn a_complete_conflict_pair_cannot_replace_a_different_cause_or_the_independent_switch() {
        let check = |causes: &[LocalCause], count| {
            let mut remaining = Remaining::default();
            for cause in causes {
                remaining.local(*cause);
            }
            remaining.reason(count)
        };
        use LocalCause::*;
        assert_eq!(check(&[], 0), Progress::Remediation);
        assert_eq!(check(&[ConflictPair], 2), Progress::Remediation);
        assert_eq!(check(&[ConflictPair, LegacyConflict], 2), Progress::MissingConflict);
        assert_eq!(check(&[LostCustody, ConflictPair], 2), Progress::RetainedCustody);
        assert_eq!(check(&[ConflictPair, ConflictPair], 2), Progress::IssuerSwitch);
        assert_eq!(Remaining { credited: true, conflict_pairs: 1, ..Remaining::default() }.reason(2), Progress::StillCredited);
    }

    #[test]
    fn switching_requires_exact_pair_count_and_no_unresolved_cause() {
        assert!(!Remaining::default().resolved(0));
        let complete = Remaining { conflict_pairs: 2, ..Remaining::default() };
        assert!(complete.resolved(2));
        assert!(!complete.resolved(1));
        assert!(!complete.resolved(3));
        for r in [
            Remaining { credited: true, ..Remaining::default() },
            Remaining { admissible: true, ..Remaining::default() },
            Remaining { expired: true, ..Remaining::default() },
            Remaining { custody: true, ..Remaining::default() },
            Remaining { missing_conflict: true, ..Remaining::default() },
        ] {
            assert!(!Remaining { conflict_pairs: 2, ..r }.resolved(2));
        }
    }

    #[test]
    fn a_later_cut_or_expiry_never_clears_the_remediation_gate() {
        let h = Hash64::from_u64_word;
        let mut one = Remaining::default();
        let mut visits = 0;
        one.notice(h(3), h(3), |_| {
            visits += 1;
            Ok(Recheck::OutsideReplayWindow)
        })
        .unwrap();
        assert_eq!(visits, 1);
        assert_eq!(one.reason(1), Progress::ExpiredOnly);
        let mut two = Remaining::default();
        two.notice(h(3), h(4), |at| Ok(if at == h(3) { Recheck::Admissible } else { Recheck::OutsideReplayWindow })).unwrap();
        assert_eq!(two.reason(1), Progress::StillAdmissible);
        assert_eq!(Remaining { custody: true, ..Remaining::default() }.reason(1), Progress::RetainedCustody);
    }
}
