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
struct Remaining {
    credited: bool,
    admissible: bool,
    expired: bool,
    custody: bool,
}

impl Remaining {
    fn notice(&mut self, anchor: Hash64, export: Hash64, mut at: impl FnMut(Hash64) -> io::Result<Recheck>) -> io::Result<()> {
        let points = [Some(anchor), (export != anchor).then_some(export)];
        each(points.into_iter().flatten(), |point| {
            match at(point)? {
                Recheck::Credited => self.credited = true,
                Recheck::Admissible => self.admissible = true,
                Recheck::OutsideReplayWindow => self.expired = true,
            }
            Ok(())
        })
    }

    fn reason(self) -> Progress {
        if self.credited {
            Progress::StillCredited
        } else if self.admissible {
            Progress::StillAdmissible
        } else if self.expired {
            Progress::ExpiredOnly
        } else if self.custody {
            Progress::RetainedCustody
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
    native: &dyn ConsensusApi,
) -> io::Result<Progress> {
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
            check_local_cause(guard.manifest, item.name, &bytes)?;
            guard.stopped_origin(target)?;
            if read(&guard.source)? != target {
                return Err(super::super::unavailable("local distribution still points to the former generation"));
            }
            remaining.custody |= item.name == "lost-custody-v1";
        }
        Ok(())
    })?;
    confirm_publication(cut, publication(native)?)?;
    Ok(remaining.reason())
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    (2, false) => Ok(Recheck::Credited),
                    _ => Ok(Recheck::Admissible),
                }
            })
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(checked, [(1, h(3)), (1, h(4)), (2, h(3)), (2, h(4))]);
        assert_eq!(unresolved.reason(), Progress::StillCredited);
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
        assert_eq!(one.reason(), Progress::ExpiredOnly);
        let mut two = Remaining::default();
        two.notice(h(3), h(4), |at| Ok(if at == h(3) { Recheck::Admissible } else { Recheck::OutsideReplayWindow })).unwrap();
        assert_eq!(two.reason(), Progress::StillAdmissible);
        assert_eq!(Remaining { custody: true, ..Remaining::default() }.reason(), Progress::RetainedCustody);
    }
}
