//! Reproduce each original and inspect both protected points on the
//! installed corrected reader. Missing material and negative admission
//! are never sufficient to authorize a local or consensus restart.
use super::super::mounted::Inspection;
use super::*;
use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
use kaspa_consensus_core::palw_gc2::court_v3::notice::Recheck;

/// Visit every independent cause, including both points of each notice.
/// The cold reader retries a typed resource wait. Never let one mask a
/// different cause that requires a new approval, original or selection.
/// Within each class retain the first failure and its typed source.
fn each<T>(items: impl IntoIterator<Item = T>, mut check: impl FnMut(T) -> io::Result<()>) -> io::Result<()> {
    let mut failure = None;
    let mut wait = None;
    for item in items {
        if let Err(error) = check(item) {
            if Wait::classify(&error).is_some() {
                wait.get_or_insert(error);
            } else {
                failure.get_or_insert(error);
            }
        }
    }
    failure.or(wait).map_or(Ok(()), Err)
}

#[derive(Default)]
struct Remaining {
    credited: bool,
    admissible: bool,
    expired: bool,
    custody: bool,
    consensus_fault: bool,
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
            LocalCause::ConsensusFault => self.consensus_fault = true,
            LocalCause::LegacyConflict => self.missing_conflict = true,
            LocalCause::ConflictPair => self.conflict_pairs += 1,
        }
    }

    fn include(&mut self, result: &Self) {
        self.credited |= result.credited;
        self.admissible |= result.admissible;
        self.expired |= result.expired;
        self.custody |= result.custody;
        self.consensus_fault |= result.consensus_fault;
        self.missing_conflict |= result.missing_conflict;
        // One successfully superseded pair cannot clear two originals.
        if result.resolved(1) {
            self.conflict_pairs += 1;
        }
    }

    fn blocker(&self) -> Option<Progress> {
        if self.consensus_fault {
            Some(Progress::ConsensusFault)
        } else if self.credited {
            Some(Progress::StillCredited)
        } else if self.admissible {
            Some(Progress::StillAdmissible)
        } else if self.expired {
            Some(Progress::ExpiredOnly)
        } else if self.custody {
            Some(Progress::RetainedCustody)
        } else if self.missing_conflict {
            Some(Progress::MissingConflict)
        } else {
            None
        }
    }

    // Only an independently superseded, fully retained conflict pair has
    // a positive resolution in this verifier. Expiry and non-admission are
    // never a resolution of a notice. Keep this independent of RPC labels.
    pub(super) fn resolved(&self, count: usize) -> bool {
        count != 0 && self.conflict_pairs == count && self.blocker().is_none()
    }

    pub(super) fn reason(self, count: usize) -> Progress {
        if let Some(reason) = self.blocker() {
            reason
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

// Each result belongs to one exact original on one selected publication.
// The approved identity includes the evidence bytes, not just a label.
pub(super) struct Assessment<'a> {
    cut: Publication,
    rows: std::collections::BTreeMap<&'a str, (Original<'a>, Remaining)>,
}

impl<'a> Assessment<'a> {
    fn examine(
        cut: Publication,
        causes: &'a [Cause<'a>],
        mut visit: impl FnMut(&Cause<'_>, &mut Remaining) -> io::Result<()>,
    ) -> io::Result<Self> {
        let mut rows = std::collections::BTreeMap::new();
        each(causes, |item| {
            let std::collections::btree_map::Entry::Vacant(slot) = rows.entry(item.name) else {
                return Err(invalid("repeated recovery cause"));
            };
            if !valid_cause(item.name) {
                return Err(invalid("invalid recovery cause"));
            }
            // Reserve the name before reading. A temporary wait cannot
            // allow another entry to replace the same approved cause.
            let (_, result) = slot.insert((item.original, Remaining::default()));
            visit(item, result)
        })?;
        Ok(Self { cut, rows })
    }

    // A successful read can itself establish that the writer must stay
    // stopped. Never retry the whole cold adoption until its deadline
    // just because a different cause or a later payment read would wait.
    // Partial observations can only veto. The final gate still consumes
    // every exact original and the independently recomputed payment cut.
    fn for_writer(
        cut: Publication,
        causes: &'a [Cause<'a>],
        mut visit: impl FnMut(&Cause<'_>, &mut Remaining) -> io::Result<()>,
        current: impl FnOnce() -> io::Result<Publication>,
        report: impl FnOnce(Progress),
    ) -> io::Result<Self> {
        let mut observed = Remaining::default();
        let assessment = Self::examine(cut, causes, |item, row| {
            let result = visit(item, row);
            observed.include(row);
            result
        });
        // Keep invalid originals and untyped reader failures intact. A
        // missing observation alone must not convert a resource wait into
        // a permanent hold. Never report a stale selected observation.
        if let Err(error) = &assessment
            && (Wait::classify(error).is_none() || observed.blocker().is_none())
        {
            return assessment;
        }
        confirm_publication(cut, current()?)?;
        if !observed.resolved(causes.len()) {
            let reason = observed.blocker().unwrap_or(Progress::Remediation);
            report(reason);
            return Err(super::super::unavailable(format!("corrected writer remains stopped pending {reason:?}")));
        }
        assessment
    }

    #[cfg(test)]
    pub(super) fn local_fixture(cut: Publication, causes: &'a [Cause<'a>], pin: ManifestV1, bytes: &[u8]) -> io::Result<Self> {
        Self::examine(cut, causes, |cause, row| {
            if sha256_reader(bytes)? != cause.original.sha256 || bytes.len() as u64 != cause.original.bytes {
                return Err(invalid("fixture differs from original"));
            }
            row.local(check_local_cause(pin, cause.name, bytes)?);
            Ok(())
        })
    }

    pub(super) fn conclude(
        self,
        record: &CheckedRecord<'_>,
        payments: payments::Recomputed<'_>,
        cut: Publication,
    ) -> io::Result<(Option<u64>, Progress)> {
        // Archived replays may end below the current selection. Only the
        // newly reviewed physical export at this very tip can be switched.
        let (_, authenticated, _) = payments.consume(record, cut)?;
        if record.export.block != cut.tip {
            return Err(invalid("recovery switch requires the current physical payment export"));
        }
        let approved = record.approved;
        let (resolved, reason) = self.causes(approved.causes, cut)?;
        Ok(((resolved && approved.local_handoff).then_some(authenticated), reason))
    }

    fn causes(mut self, causes: &[Cause<'_>], cut: Publication) -> io::Result<(bool, Progress)> {
        confirm_publication(self.cut, cut)?;
        let mut remaining = Remaining::default();
        for item in causes {
            let (original, result) = self.rows.remove(item.name).ok_or_else(|| invalid("missing reviewed recovery cause"))?;
            if original != item.original || (result.conflict_pairs != 0 && !item.name.starts_with("conflicting-manifest-")) {
                return Err(invalid("reviewed cause differs from the approved original"));
            }
            remaining.include(&result);
        }
        if !self.rows.is_empty() {
            return Err(invalid("reviewed cause omitted from the recovery record"));
        }
        Ok((remaining.resolved(causes.len()), remaining.reason(causes.len())))
    }
}

// Receiving a new notice verifies the installed checkpoint, not the old
// one used for retained evidence replay. The corrected publisher must
// still be able to receive every currently activated notice contract.
fn receiver_checkpoint(issuer: ManifestV1, active: io::Result<Option<Hash64>>) -> io::Result<()> {
    if let Some(checkpoint) = active?
        && checkpoint != issuer.digest()?
    {
        return Err(super::super::unavailable("activated notice checkpoint differs from the recovered issuer"));
    }
    Ok(())
}

impl Guard {
    pub(super) fn check_writer_state(
        &self,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        params: &Params,
        issuer: ManifestV1,
    ) -> io::Result<()> {
        use kaspa_consensus_core::palw_gc2::court_v3::registration;
        self.check_review_state(state, params)?;
        let daa = state.last_point().ok_or_else(|| invalid("missing recovered writer point"))?.daa_score;
        let profile = params.isolated_gc2_profile_at(daa).ok_or(io::ErrorKind::Unsupported)?;
        if profile.id() != issuer.roots.policy || issuer.daa > daa {
            return Err(invalid("recovered writer outside the selected profile or history"));
        }
        let active = registration::release(profile, daa).map(|row| row.map(|r| r.activation.checkpoint));
        receiver_checkpoint(issuer, active).inspect_err(|_| self.reviewing(Progress::CorrectedProfile))
    }

    // A missing active profile is not a fault-free state. The immutable
    // first receipt remains a veto even if a later tip omits the row.
    pub(super) fn check_review_state(
        &self,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        params: &Params,
    ) -> io::Result<()> {
        let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        state.check_gc2_configured_state(params).map_err(invalid)?;
        match state.gc2_consensus_fault_receipt(profile.id()) {
            Ok(None) => Ok(()),
            fault => {
                self.reviewing(Progress::ConsensusFault);
                fault.and_then(|_| Err(super::super::unavailable("selected Court fault requires an activated recovery rule")))
            }
        }
    }
}

// Never infer a historical clearance from a filename or a later valid
// manifest. The same retained pair must still describe this original owner.
pub(super) fn retained(guard: &Guard, approved: &Approved<'_>) -> io::Result<()> {
    if approved.causes.is_empty() {
        return Err(invalid("empty historical recovery inventory"));
    }
    each(approved.causes, |item| {
        if !item.name.starts_with("conflicting-manifest-") {
            return Err(invalid("historical cause lacks a positive remedy"));
        }
        let bytes = item.original.check(&guard.evidence.join(item.name))?;
        if check_local_cause(guard.manifest, item.name, &bytes)? != LocalCause::ConflictPair {
            return Err(invalid("historical conflicting pair changed"));
        }
        Ok(())
    })
}

fn complete_local(guard: &Guard, item: &Cause<'_>, path: &Path) -> io::Result<()> {
    if !valid_cause(item.name) || item.original.bytes > 4096 || !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("unbounded interrupted local original"));
    }
    let source = fs::File::open(path)?;
    super::super::mounted::same(&source, path)?;
    let bytes = item.original.check(path)?;
    match check_local_cause(guard.manifest, item.name, &bytes)? {
        LocalCause::ConflictPair | LocalCause::LostCustody | LocalCause::ConsensusFault => (),
        LocalCause::LegacyConflict => return Err(invalid("incomplete legacy conflict")),
    }
    super::super::mounted::same(&source, path)?;
    guard.resume_incident(item.name, &source, &[&bytes])
}

// This is evidence preservation under the stopped issuer, never a remedy.
// The live worker can independently finish notice saves. A cold corrected
// reader has no running workers yet, so it must do so before taking a view.
pub(super) fn complete_pending(
    guard: &Guard,
    params: &Params,
    reader: Reader<'_>,
    mut selected_fault: impl FnMut(Hash64) -> io::Result<kaspa_consensus_core::palw_state_v2::Gc2FaultReceipt>,
) -> io::Result<()> {
    guard.reviewing(Progress::IncompleteOriginal);
    let approved = guard.checked_cold_approval()?;
    each(approved.causes, |item| {
        if !valid_cause(item.name) {
            return Err(invalid("invalid interrupted cause name"));
        }
        if item.name.starts_with("conflicting-manifest-") {
            guard.finish_distribution(item.name, Some((item.original.sha256, item.original.bytes)))?;
            item.original.check(&guard.evidence.join(item.name))?;
            return Ok(());
        }
        let (path, pending) = guard.incident_path(item.name)?;
        if !pending {
            return Ok(());
        }
        if item.name == "lost-custody-v1" {
            guard.finish_custody_loss(item.original.sha256, item.original.bytes)?;
            item.original.check(&guard.evidence.join(item.name))?;
            return Ok(());
        }
        if let Some(id) = item.name.strip_prefix("notice-") {
            let id = id.parse::<Hash64>().map_err(|_| invalid("invalid interrupted notice ID"))?;
            guard.retained.review(
                guard,
                params,
                reader,
                id,
                Inspection::CompletePinnedSave(item.original.sha256, item.original.bytes),
                |_, _| Ok(()),
            )?;
        } else if let Some(block) = item.name.strip_prefix(super::super::persistence::FAULT)
            && path != guard.evidence.join(item.name)
            && match fs::symlink_metadata(&path) {
                Ok(meta) => meta.is_file() && meta.len() < item.original.bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => true,
                Err(e) => return Err(e),
            }
        {
            let block = block.parse::<Hash64>().map_err(|_| invalid("invalid interrupted Court fault block"))?;
            guard.finish_pinned_fault(block, (item.original.sha256, item.original.bytes), || selected_fault(block))?;
        } else {
            complete_local(guard, item, &path)?;
        }
        item.original.check(&guard.evidence.join(item.name))?;
        Ok(())
    })
}

pub(super) fn recheck<'a>(
    guard: &Guard,
    approved: &Approved<'a>,
    target: ManifestV1,
    export: Hash64,
    cut: Publication,
    params: &Params,
    reader: Reader<'_>,
) -> io::Result<Assessment<'a>> {
    if approved.causes.is_empty() || cut.tip != export {
        return Err(super::super::unavailable("missing causes or another installed export"));
    }
    let visit = |item: &Cause<'_>, remaining: &mut Remaining| {
        if let Some(id) = item.name.strip_prefix("notice-") {
            let id = id.parse::<Hash64>().map_err(|_| invalid("invalid approved notice ID"))?;
            guard.retained.review(guard, params, reader, id, Inspection::Pinned(item.original.sha256), |branch, bytes| {
                // Consume the same bounded envelope authenticated by the old
                // replay. No reopen, reconstructed witness or peer's decision.
                if branch != target.block && !reader.ancestor(branch, target.block)? {
                    return Err(invalid("recovery anchor does not cover the retained notice observation"));
                }
                if guard.corrected.is_none() {
                    return Ok(()); // the old build may only reconstruct the original
                }
                remaining.notice(target.block, export, |at| {
                    reader.read_route(|native| native.gc2_review_corrected_notice_v3(cut.tip, at, branch, bytes))
                })
            })?;
        } else {
            // Re-open the actual rejected distribution or custody cause.
            // The corrected file must replace it on the independently pinned
            // channel, not just on the operator's candidate path.
            let bytes = item.original.check(&guard.evidence.join(item.name))?;
            let cause = if item.name.starts_with(super::super::persistence::FAULT) {
                let receipt = super::super::persistence::check_fault(guard.manifest, item.name, &bytes)?;
                handoff::retained_fault(params, reader, cut.tip, receipt)
                    .inspect_err(|_| guard.reviewing(Progress::SelectedHistory))?
            } else {
                check_local_cause(guard.manifest, item.name, &bytes)?
            };
            if guard.stopped_origin(target)? != target {
                return Err(super::super::unavailable("local distribution still points to the former generation"));
            }
            remaining.local(cause);
        }
        Ok(())
    };
    if matches!(reader, Reader::Opening(_)) {
        return Assessment::for_writer(cut, approved.causes, visit, || publication(reader), |step| guard.reviewing(step));
    }
    // The online reader only reconstructs evidence and payment history.
    let assessment = Assessment::examine(cut, approved.causes, visit)?;
    confirm_publication(cut, publication(reader)?)?;
    Ok(assessment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovered_writer_must_accept_the_active_notice_checkpoint_even_after_an_ordinary_update() {
        use super::super::super::tests::local;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(dir.path()).manifest;
        let next = |m: ManifestV1| ManifestV1 { generation: m.generation + 1, previous: m.digest().unwrap(), ..m };
        let corrected = next(old);
        let successor = next(corrected);
        for (prior, issuer) in [(old, corrected), (corrected, successor)] {
            receiver_checkpoint(issuer, Ok(None)).unwrap();
            receiver_checkpoint(issuer, Ok(Some(issuer.digest().unwrap()))).unwrap();
            assert!(receiver_checkpoint(issuer, Ok(Some(prior.digest().unwrap()))).is_err());
            assert!(receiver_checkpoint(issuer, Err(invalid("ambiguous active contract"))).is_err());
        }
    }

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
    fn same_count_cannot_replace_a_cause_or_reuse_an_old_selected_review() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let first = format!("conflicting-manifest-{}", h(1));
        let second = format!("conflicting-manifest-{}", h(2));
        let a = Original { sha256: "a", bytes: 1 };
        let b = Original { sha256: "b", bytes: 2 };
        let causes = [Cause { name: &first, original: a }, Cause { name: &second, original: b }];
        let inspect = || {
            Assessment::examine(cut, &causes, |_, row| {
                row.local(LocalCause::ConflictPair);
                Ok(())
            })
            .unwrap()
        };
        assert_eq!(inspect().causes(&causes, cut).unwrap(), (true, Progress::IssuerSwitch));
        assert!(inspect().causes(&causes, Publication { import_epoch: 4, ..cut }).is_err());
        assert!(inspect().causes(&causes[..1], cut).is_err());
        for replacement in [
            Cause { name: &first, original: a },
            Cause { name: &second, original: Original { bytes: 3, ..b } },
            Cause { name: &second, original: Original { sha256: "c", ..b } },
            Cause { name: "lost-custody-v1", original: b },
        ] {
            assert!(inspect().causes(&[Cause { name: &first, original: a }, replacement], cut).is_err());
        }
        let misassigned = Assessment::examine(cut, &causes, |item, row| {
            if item.name == first.as_str() {
                row.local(LocalCause::ConflictPair);
                row.local(LocalCause::ConflictPair);
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(misassigned.causes(&causes, cut).unwrap(), (false, Progress::Remediation));
    }

    #[test]
    fn approved_pairs_do_not_clear_a_separate_expired_notice_or_lost_custody() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let pair = format!("conflicting-manifest-{}", h(1));
        let notice = format!("notice-{}", h(2));
        let original = Original { sha256: "a", bytes: 1 };
        for (cause, reason) in [(notice.as_str(), Progress::ExpiredOnly), ("lost-custody-v1", Progress::RetainedCustody)] {
            let causes = [Cause { name: &pair, original }, Cause { name: cause, original: Original { sha256: "b", bytes: 2 } }];
            let review = Assessment::examine(cut, &causes, |item, result| {
                if item.name == pair.as_str() {
                    result.local(LocalCause::ConflictPair);
                } else if item.name == notice.as_str() {
                    result.notice(h(3), h(4), |_| Ok(Recheck::OutsideReplayWindow))?;
                } else {
                    result.local(LocalCause::LostCustody);
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(review.causes(&causes, cut).unwrap(), (false, reason));
        }
    }

    #[test]
    fn independently_replaced_distribution_does_not_clear_a_selected_fault_after_reorg() {
        use super::super::super::{
            persistence::{FAULT, fault_fixture},
            tests::local,
        };
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(dir.path()).manifest;
        let other = ManifestV1 { expires_ms: old.expires_ms + 1, ..old };
        let fault = fault_fixture(old, 73);
        let bytes = borsh::to_vec(&(old, fault)).unwrap();
        let name = format!("{FAULT}{}", fault.accepting_block());
        let pair = format!("conflicting-manifest-{}", other.digest().unwrap());
        let pin = Original { sha256: "fixture", bytes: 1 };
        let causes = [Cause { name: &pair, original: pin }, Cause { name: &name, original: pin }];
        let cut = Publication { tip: Hash64::from_u64_word(74), generation: 3, import_epoch: 4 };
        let assess = |items| {
            Assessment::examine(cut, items, |item, result| {
                let raw = if item.name == name.as_str() { bytes.clone() } else { borsh::to_vec(&(old, other))? };
                result.local(check_local_cause(old, item.name, &raw)?);
                Ok(())
            })
            .unwrap()
            .causes(items, cut)
            .unwrap()
        };
        assert_eq!(assess(&causes[..1]), (true, Progress::IssuerSwitch));
        assert_eq!(assess(&causes), (false, Progress::ConsensusFault));
        assert!(check_local_cause(other, &name, &bytes).is_err());
        assert!(check_local_cause(old, &format!("{FAULT}{}", cut.tip), &bytes).is_err());
        let changed =
            ManifestV1 { roots: kaspa_consensus_core::pq_accounts::trust_anchor::Roots { policy: cut.tip, ..old.roots }, ..old };
        assert!(check_local_cause(changed, &name, &borsh::to_vec(&(changed, fault)).unwrap()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cold_save_finishes_only_the_pinned_conflict_pair_with_its_original_intent() {
        use sha2::{Digest, Sha256};
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = super::super::super::tests::local(dir.path());
        guard.seal(true).unwrap();
        guard.stop("lost-custody-v1", &borsh::to_vec(&guard.manifest).unwrap()).unwrap();
        let old = guard.manifest;
        let other = ManifestV1 { expires_ms: old.expires_ms + 1, ..old };
        let name = format!("conflicting-manifest-{}", other.digest().unwrap());
        let bytes = borsh::to_vec(&(old, other)).unwrap();
        let sha = sha256_reader(bytes.as_slice()).unwrap();
        let original = Original { sha256: &sha, bytes: bytes.len() as u64 };
        let item = Cause { name: &name, original };
        let intent = guard.evidence.join(format!("pending-v1-{name}"));
        let path = guard.evidence.join(format!("staging-v1-{name}"));
        let final_path = guard.evidence.join(&name);
        fs::write(&path, &bytes).unwrap();
        assert!(complete_local(&guard, &item, &path).is_err());
        fs::write(&intent, [1; 32]).unwrap();
        assert!(complete_local(&guard, &item, &path).is_err());
        let digest = Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&bytes).finalize();
        fs::write(&intent, digest).unwrap();
        fs::write(&path, &bytes[1..]).unwrap();
        assert!(complete_local(&guard, &item, &path).is_err());
        fs::write(&path, &bytes).unwrap();
        let wrong = Cause { name: &name, original: Original { sha256: "other", ..original } };
        assert!(complete_local(&guard, &wrong, &path).is_err());
        assert!(intent.exists() && !final_path.exists());
        complete_local(&guard, &item, &path).unwrap();
        assert_eq!(fs::read(&final_path).unwrap(), bytes);
        assert!(!intent.exists() && !path.exists());
        assert!(guard.is_held());
        assert!(guard.permit().is_err());
        assert!(guard.checked_cold_approval().is_err());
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
    fn cold_writer_stays_stopped_on_an_observed_notice_even_when_another_read_waits() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let names = [format!("notice-{}", h(1)), format!("notice-{}", h(2))];
        let original = Original { sha256: "a", bytes: 1 };
        let causes = names.each_ref().map(|name| Cause { name: name.as_str(), original });
        for (observed, expected) in [
            (Recheck::Credited(credit()), Progress::StillCredited),
            (Recheck::Admissible, Progress::StillAdmissible),
            (Recheck::OutsideReplayWindow, Progress::ExpiredOnly),
        ] {
            for at in 0..4 {
                let mut reads = 0;
                let mut reason = None;
                let result = Assessment::for_writer(
                    cut,
                    &causes,
                    |_, row| {
                        row.notice(h(8), cut.tip, |_| {
                            reads += 1;
                            if reads == at + 1 { Ok(observed) } else { Err(Wait::Memory.error("waiting for history")) }
                        })
                    },
                    || Ok(cut),
                    |step| reason = Some(step),
                );
                assert_eq!(reads, 4);
                assert_eq!(reason, Some(expected));
                assert_eq!(Wait::classify(&result.err().unwrap()), None);
            }
        }
    }

    #[test]
    fn cold_writer_defers_payments_until_every_local_cause_is_superseded_on_the_same_cut() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let pair = format!("conflicting-manifest-{}", h(1));
        let fault = format!("{}{}", super::super::super::persistence::FAULT, h(2));
        let original = Original { sha256: "a", bytes: 1 };
        for (name, local, expected) in [
            ("lost-custody-v1", LocalCause::LostCustody, Progress::RetainedCustody),
            ("conflicting-generation", LocalCause::LegacyConflict, Progress::MissingConflict),
            (fault.as_str(), LocalCause::ConsensusFault, Progress::ConsensusFault),
        ] {
            let causes = [Cause { name, original }, Cause { name: &pair, original }];
            let visit = |item: &Cause<'_>, row: &mut Remaining| {
                row.local(if item.name == name { local } else { LocalCause::ConflictPair });
                Ok(())
            };
            let mut reason = None;
            let result = Assessment::for_writer(cut, &causes, visit, || Ok(cut), |step| reason = Some(step));
            assert_eq!(reason, Some(expected));
            assert_eq!(Wait::classify(&result.err().unwrap()), None);
            let stale = Publication { import_epoch: 4, ..cut };
            assert!(Assessment::for_writer(cut, &causes, visit, || Ok(stale), |_| panic!("stale observation")).is_err());
            let reviewed = Assessment::for_writer(cut, &causes[1..], visit, || Ok(cut), |_| panic!()).unwrap();
            assert!(reviewed.causes(&causes, cut).is_err());
        }
    }

    #[test]
    fn cold_writer_retries_only_missing_observations_and_rejects_a_repeated_waiting_cause() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let pair = format!("conflicting-manifest-{}", h(1));
        let original = Original { sha256: "a", bytes: 1 };
        let causes = [Cause { name: &pair, original }, Cause { name: &pair, original }];
        let read = |items| {
            Assessment::for_writer(
                cut,
                items,
                |_, _| Err(Wait::Storage.error("awaiting original")),
                || panic!("no observation"),
                |_| panic!("no cause verdict"),
            )
            .err()
            .unwrap()
        };
        assert_eq!(Wait::classify(&read(&causes[..1])), Some(Wait::Storage));
        assert_eq!(read(&causes).kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn stopped_review_never_retries_a_mixed_rejection_as_a_temporary_read() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let names = [format!("notice-{}", h(1)), format!("notice-{}", h(2))];
        let original = Original { sha256: "a", bytes: 1 };
        let causes = names.each_ref().map(|name| Cause { name: name.as_str(), original });
        // All four positions can report the permanent condition. A typed
        // wait on another position can also have kind WouldBlock.
        for reason in [io::ErrorKind::InvalidData, io::ErrorKind::WouldBlock, io::ErrorKind::Unsupported] {
            for stop in 0..4 {
                let mut visits = Vec::new();
                let result = Assessment::examine(cut, &causes, |cause, row| {
                    row.notice(h(8), cut.tip, |point| {
                        let at = visits.len();
                        visits.push((cause.name.to_owned(), point));
                        if at == stop {
                            return Err(io::Error::new(reason, "requires new review"));
                        }
                        Err(Wait::Source.error("temporary read"))
                    })
                });
                let error = result.err().unwrap();
                assert_eq!(error.kind(), reason);
                assert_eq!(Wait::classify(&error), None);
                assert_eq!(visits.len(), 4);
                for (i, (name, point)) in visits.iter().enumerate() {
                    assert_eq!(name, &names[i / 2]);
                    assert_eq!(*point, [h(8), cut.tip][i % 2]);
                }
            }
        }
    }

    #[test]
    fn temporary_cause_reads_keep_the_first_wait_and_recheck_both_points_on_resume() {
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(9), generation: 2, import_epoch: 3 };
        let name = format!("notice-{}", h(1));
        let causes = [Cause { name: &name, original: Original { sha256: "a", bytes: 1 } }];
        let mut visits = Vec::new();
        let mut review = |unavailable: bool| {
            Assessment::examine(cut, &causes, |_, row| {
                row.notice(h(8), cut.tip, |point| {
                    visits.push(point);
                    if unavailable {
                        let wait = if point == h(8) { Wait::Memory } else { Wait::Storage };
                        return Err(wait.error("temporary admission"));
                    }
                    Ok(Recheck::OutsideReplayWindow)
                })
            })
        };
        assert_eq!(Wait::classify(&review(true).err().unwrap()), Some(Wait::Memory));
        assert_eq!(review(false).unwrap().causes(&causes, cut).unwrap(), (false, Progress::ExpiredOnly));
        assert_eq!(visits, [h(8), cut.tip, h(8), cut.tip]);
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
            Remaining { consensus_fault: true, ..Remaining::default() },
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
