//! Cold-start handoff only. The retained reader can never publish the new
//! issuer. Its replacement must reopen the same VERIFIED database and
//! authenticate the archive and committed handoff before acquiring a lease.
use super::*;
#[cfg(test)]
use crate::model::stores::gc2_bootstrap::trust::CUSTODY;
use crate::model::stores::gc2_bootstrap::trust::{self, Gc2Profile, HEAD, HEALTHY, Input, OBSERVED};
use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV2;
use kaspa_consensus_core::palw_state_v2::Gc2FaultReceipt;
use std::{collections::HashMap, io::Write, sync::Arc};

mod history;
mod interrupted;
mod ordinary;
pub(in crate::model::stores::gc2_bootstrap::trust) use history::load_history;
mod staging;
mod successor;
pub(crate) use successor::{permit_successor, record_successor};

type Properties = HashMap<Vec<u8>, Vec<u8>>;
const HANDOFF: &[u8] = b"gc2/t13/trust/recovery/v1";
const VERIFIED: &[u8] = b"gc2/recovery/verified/v1";
const PROTECTED: &[u8] = b"gc2/t13/trust/protected/v1";

// A separate, explicit pin in the operator inventory. Requesting review
// alone is read-only, even if all independent checks succeed.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Adoption {
    record_sha256: String,
    archive: PathBuf,
}

impl Request {
    pub(crate) fn archive(&self) -> Option<&Path> {
        self.adopt.as_ref().map(|a| a.archive.as_path())
    }

    pub(super) fn destination(&self, evidence: &Path) -> io::Result<&Path> {
        let adoption = self.adopt.as_ref().ok_or_else(|| invalid("explicit operator recovery pin required"))?;
        let path = &adoption.archive;
        if adoption.record_sha256 != self.sha256
            || self.sha256.len() != 64
            || path == evidence
            || path.parent() != evidence.parent()
            || !fs::symlink_metadata(path)?.is_dir()
            || path.canonicalize()? != *path
        {
            return Err(invalid("recovery needs the exact record and a separate canonical sibling archive"));
        }
        Ok(path)
    }
}

#[derive(Debug)]
pub(in crate::model::stores::gc2_bootstrap::trust) struct Archive {
    old: Arc<Guard>,
    pub(in crate::model::stores::gc2_bootstrap::trust) target: ManifestV1,
    issuer: std::sync::OnceLock<fs::File>,
    current: std::sync::OnceLock<fs::File>,
    originals: sources::Sources,
    adoption: std::sync::OnceLock<Option<history::Adopted>>,
    payments: std::sync::OnceLock<payments::Live<'static>>,
    pub(in crate::model::stores::gc2_bootstrap::trust) original_end_ms: u64,
}

impl Archive {
    pub(in crate::model::stores::gc2_bootstrap::trust) fn writer_record(&self) -> io::Result<companion::recovery::Record> {
        let r = self.old.review.as_ref().ok_or_else(|| invalid("missing retained writer review"))?;
        let adoption = r.adopt.as_ref().ok_or_else(|| invalid("missing retained writer pin"))?;
        Ok(companion::recovery::Record {
            network: r.network.clone(),
            record: r.record.clone(),
            sha256: r.sha256.clone(),
            manifest: r.manifest.clone(),
            generation: r.generation.clone(),
            generation_sha256: r.generation_sha256.clone(),
            paid: r.paid,
            operator_digest: r.operator_digest,
            adopt: companion::recovery::Adoption { archive: adoption.archive.clone(), record_sha256: adoption.record_sha256.clone() },
        })
    }

    pub(in crate::model::stores::gc2_bootstrap::trust) fn confirm(&self) -> io::Result<()> {
        let input = self.old.review.as_ref().ok_or_else(|| invalid("missing retained archive"))?;
        self.originals.confirm(&self.old, input, self.old.approval(input)?)?;
        self.confirm_issuer()
    }
}

pub(in crate::model::stores::gc2_bootstrap::trust) fn archived(
    input: &Input,
    profile: Gc2Profile,
    current: ManifestV1,
    installed: Release,
) -> io::Result<Option<Archive>> {
    let Some(request) = &input.recovery_review else { return Ok(None) };
    if request.adopt.is_none() {
        return Ok(None);
    }
    let archive = open_record(request, &input.evidence, profile, installed)?;
    let issued = read(&input.evidence.join(companion::OWNER))?;
    if (issued != current && current.transition(Some(&issued))? != Decision::Update)
        || archive.target.generation > current.generation
        || (archive.target.generation == current.generation && current != archive.target)
        || (archive.target == current && archive.old.corrected.as_ref().map(|v| v.0) != Some(installed))
    {
        return Err(invalid("recovery archive or installed issuer mismatch"));
    }
    Ok(Some(archive))
}

fn open_record(request: &Request, destination: &Path, profile: Gc2Profile, installed: Release) -> io::Result<Archive> {
    let evidence = request.destination(destination)?.join("original");
    let target = read(&request.manifest)?;
    let retained = read(&evidence.join(companion::OWNER))?;
    if profile.public_activation_id().is_some() || retained.digest()? != target.previous {
        return Err(invalid("missing isolated recovery predecessor"));
    }
    // Historical releases come only from the original independent record.
    // A future normal update has a different installed release and source.
    let pin = retained.digest()?;
    let old_release = APPROVED
        .iter()
        .find(|row| row.old.digest == pin && row.record.sha256 == request.sha256)
        .ok_or_else(|| invalid("missing historical recovery release"))?
        .old;
    let approved = lookup(APPROVED, old_release, &request.sha256, false)?;
    if !approved.local_handoff
        || installed.network != approved.corrected.network
        || installed.genesis != approved.corrected.genesis
        || installed.params != approved.corrected.params
    {
        return Err(invalid("recovery does not cover this installed network"));
    }
    let previous = Input {
        manifest: request.manifest.clone(),
        evidence,
        operator_digest: request.operator_digest,
        recovery_history: Vec::new(),
        recovery_review: Some(request.clone()),
        notice_archive: None,
    };
    let (prior, original, owner) =
        stopped_predecessor(&previous, approved.corrected)?.ok_or_else(|| invalid("archive is not the stopped predecessor"))?;
    let old = trust::open_guard(&previous, prior, original, Some((approved.corrected, owner)), true, None, Vec::new())?;
    let originals = sources::Sources::capture(&old, request, old.approval(request)?)?;
    Ok(Archive {
        old,
        target,
        adoption: Default::default(),
        issuer: Default::default(),
        current: Default::default(),
        originals,
        payments: Default::default(),
        original_end_ms: approved.original_end_ms,
    })
}

fn identity(path: &Path) -> io::Result<[(u64, u64); 3]> {
    identity_with_issuer(path, &path.join(companion::OWNER))
}

#[cfg(unix)]
fn identity_with_issuer(path: &Path, issuer: &Path) -> io::Result<[(u64, u64); 3]> {
    use std::os::unix::fs::MetadataExt;
    let marker = if path.join(HEALTHY).try_exists()? { HEALTHY } else { "stopped-v1" };
    let mut result = [(0, 0); 3];
    for (slot, name) in result.iter_mut().zip([path.to_owned(), issuer.to_owned(), path.join(marker)]) {
        let stat = fs::symlink_metadata(name)?;
        if stat.is_symlink() {
            return Err(invalid("linked recovery custody"));
        }
        *slot = (stat.dev(), stat.ino());
    }
    Ok(result)
}

#[cfg(not(unix))]
fn identity_with_issuer(_: &Path, _: &Path) -> io::Result<[(u64, u64); 3]> {
    Err(io::ErrorKind::Unsupported.into())
}

fn receipt(input: &Request, from: ManifestV1, to: ManifestV1, props: &Properties, old: &Path, new: &Path) -> io::Result<Vec<u8>> {
    let owner = props.get(VERIFIED).ok_or_else(|| invalid("missing recovery owner"))?;
    let raw = receipt_with_issuer(input, from, to, owner, old, new, &new.join(companion::OWNER))?;
    history::bind(raw, props)
}

fn receipt_with_issuer(
    input: &Request,
    from: ManifestV1,
    to: ManifestV1,
    owner: &[u8],
    old: &Path,
    new: &Path,
    issuer: &Path,
) -> io::Result<Vec<u8>> {
    let archive = input.archive().ok_or_else(|| invalid("missing operator recovery archive"))?;
    borsh::to_vec(&(
        owner,
        from.digest()?,
        to.digest()?,
        &input.sha256,
        &input.generation_sha256,
        archive.as_os_str().as_encoded_bytes(),
        identity(old)?,
        identity_with_issuer(new, issuer)?,
    ))
}

impl Archive {
    fn verify_originals(&self, destination: &Path) -> io::Result<()> {
        let old = &self.old;
        self.confirm()?;
        let input = old.review.as_ref().ok_or_else(|| invalid("missing archived recovery request"))?;
        let approved = old.approval(input)?;
        if input.destination(destination)?.join("original") != old.evidence || !approved.local_handoff {
            return Err(invalid("recovered issuer does not match durable publication"));
        }
        let opening = payments::independent(approved)?;
        let originals = sources::Sources::capture(old, input, approved)?;
        let CheckedRecord { target, export, .. } = approved.check(old, input)?;
        if target != self.target || read(&old.source)? != target {
            return Err(invalid("archive no longer describes a resolved distribution conflict"));
        }
        remediation::retained(old, approved)?;
        // The files contain no observation of the old native signing
        // root. Check the inventory now but never publish it as reviewed.
        opening.preflight(old, target, payments::PaymentCut::from_approved(approved, &export))?;
        old.with_drained_writers(|| originals.confirm(old, input, approved))
    }

    pub(super) fn live_payments(&self) -> io::Result<&payments::Live<'static>> {
        self.payments.get().ok_or_else(|| trust::unavailable("missing verified recovery payments"))
    }
}

#[cfg(all(test, unix))]
fn stage_files(archive: &Path, target: ManifestV1) -> io::Result<PathBuf> {
    staging::prepare(archive, target, Some("preparing-fixture"), false)?;
    Ok(archive.join("staged"))
}

fn install(
    evidence: &Path,
    archive: &Path,
    staged: &Path,
    moved: bool,
    mut confirm: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let root = evidence.parent().ok_or_else(|| invalid("missing custody parent"))?;
    let parent = fs::File::open(root)?;
    let directory = fs::File::open(archive)?;
    let original = archive.join("original");
    if !moved {
        interrupted::absent(&original)?;
        fs::rename(evidence, &original)?;
    }
    if !fs::symlink_metadata(&original)?.is_dir() {
        return Err(invalid("lost stopped predecessor before installing replacement"));
    }
    directory.sync_all()?;
    parent.sync_all()?;
    // The syncs can block. Keep the new owner staged if anything changed
    // while making the predecessor durable at its final name.
    let archived = companion::recovery::stamp(&original, true)?;
    confirm(&original, staged)?;
    trust::mounted::same(&parent, root)?;
    trust::mounted::same(&directory, archive)?;
    interrupted::absent(evidence)?;
    fs::rename(staged, evidence)?;
    parent.sync_all()?;
    directory.sync_all()?;
    // The second sync can outlive a payment original or a selected cut
    // too. Keep both leases until the last review, using the new name.
    // Failure here is terminal for this attempt. Never undo the move or
    // replay the committed batch to make the old reader a writer.
    trust::mounted::same(&parent, root)?;
    trust::mounted::same(&directory, archive)?;
    interrupted::absent(staged)?;
    confirm(&original, evidence)?;
    if companion::recovery::stamp(&original, true)? != archived {
        return Err(invalid("stopped archive changed during the recovery issuer switch"));
    }
    Ok(())
}

pub(crate) fn recovering(params: &Params) -> io::Result<bool> {
    Ok(trust::guard(params)?.is_some_and(|g| g.archived.is_some() || g.review.as_ref().is_some_and(|r| r.adopt.is_some())))
}

impl Guard {
    // The earliest archived predecessor may predate the retained recovery
    // history. Never substitute its successor's timestamp in that case.
    pub(super) fn check_predecessor_time(&self, authenticated: u64) -> io::Result<()> {
        let clock = self.clock.lock().map_err(|_| trust::unavailable("stopped issuer clock unavailable"))?;
        if authenticated == 0
            || authenticated > self.manifest.issued_ms
            || clock.authenticated.is_some_and(|saved| saved != authenticated)
        {
            return Err(invalid("selected predecessor header differs from the stopped issuer clock"));
        }
        Ok(())
    }

    // The clock loaded from management may look plausible without
    // matching the exact selected header. A later ordinary successor
    // has its own protected clock, independent of this retired origin.
    fn confirm_recovered_time(&self, target: ManifestV1, authenticated: u64) -> io::Result<()> {
        if self.manifest == target {
            let clock = self.clock.lock().map_err(|_| trust::unavailable("recovery clock unavailable"))?;
            if authenticated == 0 || clock.authenticated != Some(authenticated) {
                return Err(invalid("selected recovery header differs from the protected issuer clock"));
            }
        }
        Ok(())
    }

    // A new independently approved cut cannot forget a lock or a paid
    // receipt inherited from a prior protected anchor. A newer publication
    // may include additional payments, including settlement of pending rows.
    pub(super) fn inherited_external(
        &self,
        settings: &ReplaySettings<'_>,
        reader: Reader<'_>,
        cut: Publication,
        settlements: &mut payments::Settlements,
    ) -> io::Result<Vec<payments::Inherited<'static>>> {
        use super::payments::Inherited::Selected;
        let params = settings.params;
        let mut rows = Vec::new();
        for archive in self.history.iter().chain(self.archived.iter()) {
            let old = &archive.old;
            let input = old.review.as_ref().ok_or_else(|| invalid("missing retained payment approval"))?;
            let approved = old.approval(input)?;
            let opening = payments::independent(approved)?;
            let record = approved.check(old, input)?;
            let target = record.target;
            let export = &record.export;
            if target != archive.target {
                return Err(invalid("prior payment review has another protected origin"));
            }
            // A displaced export must pass the same installation checks
            // before any of its archived suffix can enter recomputation.
            settings.check(old.manifest, target, approved, export).inspect_err(|_| self.reviewing(Progress::CorrectedProfile))?;
            let original = payments::PaymentCut::from_approved(approved, export);
            continuity([old.manifest.block, target.block, cut.tip], |a, b| reader.ancestor(a, b))?;
            rows.extend([Selected(opening.prior_external, old.manifest.block), Selected(opening.corrected_external, target.block)]);
            // Keep the archived approval across reorgs, but never present
            // an orphaned export to the selected verifier as a live tip.
            let checked = if export.block == cut.tip || reader.ancestor(export.block, cut.tip)? {
                let replay = opening.replay(old, target, approved, export, cut, params, reader)?;
                if let Some((_, external)) = opening.exported_external {
                    rows.push(Selected(external, export.block));
                }
                replay.verify(publication(reader)?)?
            } else {
                let (prefix, checked) = opening.replay_protected_prefix(old, target, approved, original, cut, params, reader)?;
                rows.push(prefix);
                checked
            };
            let (prior_root, authenticated, required) = checked.consume(&record, publication(reader)?)?;
            archive.confirm_adoption_header(authenticated)?;
            if self.archived.is_some() {
                self.confirm_recovered_time(target, authenticated)?;
            }
            let points = opening.points(old.manifest, target, original.roots(), export.daa)?;
            settlements.bind_replay(points, prior_root, opening.payments)?;
            archive.confirm()?;
            let live = opening.reviewed_archive(points, required)?;
            if let Err(later) = archive.payments.set(live)
                && archive.payments.get() != Some(&later)
            {
                return Err(invalid("reviewed payment inventory changed on reopen"));
            }
        }
        Ok(rows)
    }
}

// Pin both the native reader and its complete installed publication. A
// second internally consistent row at the same tip cannot inherit a replay.
fn confirm_installation(native: &crate::consensus::Consensus, cut: Publication, reviewed: Gc2VirtualSidecarV2) -> io::Result<()> {
    native.virtual_processor.gc2_recovery_publication_v3(cut.tip, cut.generation, Some(reviewed))?;
    confirm_publication(cut, publication(Reader::Opening(native))?)
}

#[derive(Clone, Copy)]
struct WriterCut {
    publication: Publication,
    installed: Gc2VirtualSidecarV2,
    recovered: bool,
}

impl WriterCut {
    fn check_state(&self, block: Option<Hash64>, root: Hash64) -> io::Result<()> {
        if block != Some(self.publication.tip)
            || self.installed.base.ledger_tip != self.publication.tip
            || self.installed.base.parent_palw_commitment != root
        {
            return Err(invalid("writer state differs from the selected installation"));
        }
        Ok(())
    }
}

// An interrupted stop may have only its intent or a staging prefix.
// Reacquire the original from the already installed native state, never
// from a candidate or a peer. This observation grants no writer cut.
fn stopped_fault(
    old: &Guard,
    params: &Params,
    native: &crate::consensus::Consensus,
) -> io::Result<Option<(WriterCut, Gc2FaultReceipt)>> {
    let publication = observe_publication(native, |_| Ok(()))?;
    let installed = native.virtual_processor.gc2_recovery_publication_v3(publication.tip, publication.generation, None)?;
    read_stopped_fault(old, params, Reader::Opening(native), publication, installed)
}

fn read_stopped_fault(
    old: &Guard,
    params: &Params,
    reader: Reader<'_>,
    publication: Publication,
    installed: Gc2VirtualSidecarV2,
) -> io::Result<Option<(WriterCut, Gc2FaultReceipt)>> {
    let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
    if profile.public_activation_id().is_some() || profile.id() != old.manifest.roots.policy {
        return Err(invalid("stopped reader profile changed"));
    }
    let native = reader.api();
    let cut = WriterCut { publication, installed, recovered: old.archived.is_some() };
    let seen = read_state_once(native, publication.tip, publication.tip, |state| {
        cut.check_state(state.last_point().map(|p| p.block), palw_committed_state_root_v2(state, params))?;
        state.check_gc2_configured_state(params).map_err(invalid)?;
        state.gc2_consensus_fault_receipt(profile.id())
    })?;
    let Some(fault) = seen.ok_or_else(|| invalid("missing stopped reader history"))? else { return Ok(None) };
    writer_prefix(old.manifest, installed.into(), |a, b| reader.ancestor(a, b))?;
    Ok(Some((cut, fault)))
}

// An orphaned receipt remains a local veto. Do not attribute it to a
// different selection, or turn an unavailable ancestry read into a reorg.
pub(super) fn retained_fault(params: &Params, reader: Reader<'_>, tip: Hash64, expected: Gc2FaultReceipt) -> io::Result<LocalCause> {
    let block = expected.accepting_block();
    if block == tip || reader.ancestor(block, tip)? {
        pinned_fault_at_acceptance(params, reader, tip, block, expected)?;
    }
    Ok(LocalCause::ConsensusFault)
}

// A corrected tip alone cannot supply an old incident. Reopen both sides
// of the selected decision for a complete original or a pinned interrupted
// save. Each route may wait independently and retains no partial result.
fn pinned_fault_at_acceptance(
    params: &Params,
    reader: Reader<'_>,
    tip: Hash64,
    block: Hash64,
    expected: Gc2FaultReceipt,
) -> io::Result<()> {
    if block != expected.accepting_block() {
        return Err(trust::unavailable("selected Court fault has another acceptance point"));
    }
    reader.read_route(|native| {
        read_state_once(native, tip, block, |state| {
            if state.last_point().map(|p| (p.block, p.daa_score)) != Some((block, expected.accepted_daa())) {
                return Err(invalid("wrong Court fault acceptance point"));
            }
            state.check_gc2_configured_state(params).map_err(invalid)?;
            if state.gc2_consensus_fault_receipt(expected.profile())? != Some(expected) {
                return Err(invalid("Court fault changed since its original acceptance"));
            }
            Ok(())
        })?
        .ok_or_else(|| trust::unavailable("missing Court fault acceptance history"))
    })?;
    fault_parent(params, reader, tip, expected)
}

fn fault_parent(params: &Params, reader: Reader<'_>, tip: Hash64, expected: Gc2FaultReceipt) -> io::Result<()> {
    reader.read_route(|native| {
        let mut visited = false;
        let mut matched = false;
        native.palw_gc2_read_parent_state_v1(tip, expected.accepting_block(), &mut |state| {
            matched = false;
            if std::mem::replace(&mut visited, true)
                || state.last_point().is_none_or(|p| p.block != expected.accepting_parent() || p.daa_score > expected.accepted_daa())
            {
                return Err(invalid("wrong or repeated Court fault parent"));
            }
            state.check_gc2_configured_state(params).map_err(invalid)?;
            // The native fold binds the first fault to a certificate
            // already selected before the refutation, never to a later one.
            if state.gc2_selected_certification_receipt(expected.work())?.as_ref() != Some(expected.certification())
                || state.gc2_consensus_fault_receipt(expected.profile())?.is_some()
            {
                return Err(invalid("Court fault differs from the original parent certification or first fault"));
            }
            matched = true;
            Ok(())
        })?;
        if !matched {
            return Err(trust::unavailable("missing Court fault parent history"));
        }
        Ok(())
    })
}

impl Guard {
    // The initial read may have missed a transiently unavailable history.
    // Retry one durable intent, even if the virtual tip never changes again.
    pub(in crate::model::stores::gc2_bootstrap::trust) fn retry_stopped_fault(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        block: Hash64,
    ) -> io::Result<()> {
        self.retry_fault_original(block, || {
            let reader = Reader::Online(native);
            let cut = publication(reader)?;
            let installed = self.selection.fault_publication(cut.tip, cut.generation, None)?;
            let (_, receipt) = read_stopped_fault(self, params, reader, cut, installed)?
                .ok_or_else(|| trust::unavailable("retained Court fault is not on the current selection"))?;
            self.selection.fault_publication(cut.tip, cut.generation, Some(installed))?;
            confirm_publication(cut, publication(reader)?)?;
            Ok(receipt)
        })
    }
}

// Never cache this across factory opens. A retry of a management write
// must still refer to the very same native reader and selected history.
#[must_use]
pub(crate) struct CheckedCut<'a> {
    params: &'a Params,
    native: &'a crate::consensus::Consensus,
    selected: Option<WriterCut>,
    observed: Option<(WriterCut, Gc2FaultReceipt)>,
    payments: Arc<VerifiedPayments>,
}

impl CheckedCut<'_> {
    pub(crate) fn confirm_material_source(&self, generation: u64, tip: Hash64, import_epoch: u64) -> io::Result<()> {
        let cut = self.selected.ok_or_else(|| invalid("stopped reader cannot promote an import"))?;
        confirm_publication(Publication { tip, generation, import_epoch }, cut.publication)
    }

    pub(crate) fn confirm(&self) -> io::Result<()> {
        self.confirm_with_custody(Guard::confirm_switch_custody)
    }

    fn confirm_with_custody(&self, inspect: fn(&Guard) -> io::Result<()>) -> io::Result<()> {
        let selection = self.confirm_selection();
        if self.selected.is_some()
            && let Some(owner) = trust::guard(self.params)?
        {
            // A stale cut must not mask simultaneous loss of a payment
            // original. This can run under the factory management lock.
            inspect(owner)?;
        }
        selection
    }

    fn confirm_selection(&self) -> io::Result<()> {
        let Some(owner) = trust::guard(self.params)? else {
            return if self.selected.is_none() { Ok(()) } else { Err(invalid("lost checked recovery owner")) };
        };
        let Some(cut) = self.selected else {
            return if owner.is_held() { Ok(()) } else { Err(invalid("missing writer publication")) };
        };
        if owner.is_held() {
            return Err(invalid("issuer stopped during generation switch"));
        }
        if owner.archived.is_some() != cut.recovered {
            return Err(invalid("recovery archive changed during generation switch"));
        }
        if cut.recovered {
            return confirm_installation(self.native, cut.publication, cut.installed);
        }
        self.confirm_installed(cut)
    }

    // Both an ordinary writer and a stopped observer must still own
    // the same selected row, import epoch and physical installation.
    fn confirm_installed(&self, cut: WriterCut) -> io::Result<()> {
        let publication = cut.publication;
        self.native.virtual_processor.gc2_recovery_publication_v3(publication.tip, publication.generation, Some(cut.installed))?;
        confirm_publication(publication, observe_publication(self.native, |_| Ok(()))?)
    }

    pub(crate) fn publish(&self) -> io::Result<()> {
        // Let seal_publication persist a detected cold-owner loss. A
        // pre-commit check here would return before it can save the stop.
        self.confirm_with_custody(Guard::recheck_live_custody)?;
        // Publication already owns the companion gate and brackets this
        // callback with the same on-disk checks under the marker lock.
        trust::published(
            self.params,
            || {
                self.confirm_selection()?;
                if let Some(owner) = trust::guard(self.params)? {
                    owner.selection.bind(&self.native.virtual_processor, &self.payments)?;
                }
                Ok(())
            },
            |owner| {
                // Keep the stopped reader able to observe subsequent commits
                // without ever entering the selected writer or payment path.
                if owner.corrected.is_some() || !owner.custody_stopped() {
                    return Ok(());
                }
                owner.selection.bind_stopped(&self.native.virtual_processor)?;
                if let Some((cut, receipt)) = self.observed
                    && let Err(error) = owner.reacquire_selected_fault(receipt, || self.confirm_installed(cut))
                {
                    kaspa_core::warn!("[gc2-bootstrap] stopped reader fault original pending: {error}");
                }
                Ok(())
            },
        )
    }
}

pub(crate) fn check_recovered_cut<'a>(
    params: &'a Params,
    native: &'a crate::consensus::Consensus,
    progress: &mut crate::model::stores::gc2_bootstrap::recovery::progress::Recorder<'_>,
) -> io::Result<CheckedCut<'a>> {
    let mut checked = CheckedCut { params, native, selected: None, observed: None, payments: Default::default() };
    let Some(old) = trust::guard(params)? else { return Ok(checked) };
    if old.is_held() {
        // Keep diagnostics accessible if history has not been restored.
        // Never attribute a corrected candidate's receipts to the old DB.
        if old.custody_stopped() && old.corrected.is_none() && !old.published.load(std::sync::atomic::Ordering::Acquire) {
            match stopped_fault(old, params, native) {
                Ok(observed) => checked.observed = observed,
                Err(error) => kaspa_core::warn!("[gc2-bootstrap] awaiting selected fault history: {error}"),
            }
        }
        return Ok(checked);
    }
    // Pin both representations once. A resource wait may replay a read,
    // never pick a later tip, import session or installed ledger row.
    let selection = old.review_with_custody(|| {
        let recovered = old.archived.is_some();
        let cut = if recovered { publication(Reader::Opening(native))? } else { observe_publication(native, |_| Ok(()))? };
        let installed = native.virtual_processor.gc2_recovery_publication_v3(cut.tip, cut.generation, None)?;
        Ok(WriterCut { publication: cut, installed, recovered })
    })?;
    checked.selected = Some(selection);
    let mut resumed = false;
    checked.payments = Arc::new(progress.retry(|_| {
        review_attempt(
            old,
            std::mem::replace(&mut resumed, true),
            || checked.confirm_selection(),
            || inspect_selected_cut(old, params, native, selection),
        )
    })?);
    Ok(checked)
}

// No lock, visitor, partial settlement inventory or unverified result
// survives a wait. Acquisition already checked the first attempt's cut.
fn review_attempt<T>(
    old: &Guard,
    resumed: bool,
    mut confirm: impl FnMut() -> io::Result<()>,
    inspect: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    old.review_with_custody(|| {
        if resumed {
            old.confirm_archives()?;
            confirm()?;
        }
        let result = inspect();
        match &result {
            Ok(_) => confirm()?,
            Err(error) => confirm_before_wait(error, confirm)?,
        }
        result
    })
}

// A resource wait belongs to the same physical originals and selected
// owner as the failed read. Preserve the first wait if both reads wait,
// but never let it mask a displaced generation or an interrupted check.
fn confirm_before_wait(error: &io::Error, confirm: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
    if Wait::classify(error).is_some()
        && let Err(changed) = confirm()
        && Wait::classify(&changed).is_none()
    {
        return Err(changed);
    }
    Ok(())
}

fn inspect_selected_cut(
    old: &Guard,
    params: &Params,
    native: &crate::consensus::Consensus,
    selection: WriterCut,
) -> io::Result<VerifiedPayments> {
    let WriterCut { publication: cut, installed, recovered } = selection;
    if recovered {
        // The archived export can legitimately be detached. Recheck the
        // actual payments and custody outside the management and writer locks.
        native.gc2_review_reopened_generation(
            cut.tip,
            cut.generation,
            installed.base.certified_index,
            installed.base.effective_order,
            installed.base.secure_head,
            installed.confirmed_head,
        )?;
    }
    writer_prefix(old.manifest, installed.into(), |a, b| native.virtual_processor.gc2_recovery_ancestor_v3(a, b))?;
    let mut later = payments::Settlements::default();
    let inherited = if recovered {
        let settings = ReplaySettings::installed(params)?;
        old.inherited_external(&settings, Reader::Opening(native), cut, &mut later)?
    } else {
        Vec::new()
    };
    // Also check ordinary pinned imports and restarts. A still-selected
    // tip alone does not establish the active notice checkpoint or the
    // absence of a Court stop on the state the writer is about to use.
    let visited = read_state_once(native, cut.tip, cut.tip, |state| {
        let point = state.last_point().ok_or_else(|| invalid("missing selected installation point"))?;
        selection.check_state(Some(point.block), palw_committed_state_root_v2(state, params))?;
        old.check_writer_state(state, params, old.manifest)?;
        for external in &inherited {
            external.inherited(state, &mut later)?;
        }
        Ok(recovered.then(|| (point.daa_score, state.state_root())))
    })?;
    let selected = visited.ok_or_else(|| invalid("missing selected writer history"))?;
    let reader = Reader::Opening(native);
    let opened = later.open_payment_points(old, reader, cut, &inherited)?;
    let verified = later.reopened(cut.tip, opened, |a, b| reader.ancestor(a, b))?;
    if let Some((daa, inner)) = selected {
        verified.check_opened(cut.tip, daa, || inner)?;
    }
    Ok(verified)
}

// The opening row and the offline export were checked independently.
// Join them before handing the authenticated clock to the one-shot
// switch. Compare the committed PALW root, not the inner payment root.
// A disabled EVM still has to agree exactly, including the zero value.
fn check_handoff_export(
    opening: Publication,
    installed: Gc2VirtualSidecarV2,
    selected: Publication,
    target: ManifestV1,
    export: &ReviewTip,
) -> io::Result<()> {
    confirm_publication(opening, selected)?;
    let base = installed.base;
    if selected.tip != export.block
        || base.ledger_tip != export.block
        || base.genesis != target.genesis
        || base.protocol_profile != target.roots.policy
        || base.parent_palw_commitment != export.palw
        || base.parent_utxo_commitment != export.utxo
        || base.parent_evm_commitment != export.evm
        || base.certified_index != export.certified_index
        || base.effective_order != export.effective_order
        || base.secure_head != export.secure_head
        || installed.confirmed_head != export.confirmed_head
    {
        return Err(invalid("approved payment export differs from the installed recovery publication"));
    }
    Ok(())
}

// The outer error belongs to the read phase. Consume the one-shot
// handoff before any staging operation so that a disk failure, even
// before the management batch, is never interpreted as a replay wait.
fn stopped_attempt<F>(
    handoff: &mut Option<F>,
    mut confirm: impl FnMut() -> io::Result<()>,
    replay: impl FnOnce(&mut dyn FnMut(ManifestV1, u64, Publication) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<io::Result<()>>
where
    F: FnOnce(ManifestV1, u64, Publication) -> io::Result<()>,
{
    if handoff.is_none() {
        return Err(invalid("recovery handoff was already attempted"));
    }
    confirm()?;
    let mut requested = false;
    let result = replay(&mut |target, authenticated, cut| {
        if std::mem::replace(&mut requested, true) {
            return Err(invalid("repeated recovery handoff"));
        }
        // The selected replay may have outlived its management owner.
        // Check again before consuming the only staging attempt. A typed
        // read wait here can still restart the whole review without writes.
        confirm()?;
        let finish = handoff.take().ok_or_else(|| invalid("missing recovery handoff"))?;
        finish(target, authenticated, cut)
    });
    if handoff.is_none() {
        return Ok(result);
    }
    // If the replay stopped before requesting the handoff, the second
    // owner check in the callback has not run. Check before arming a
    // wait as well as on resume. Never probe a consumed staging attempt.
    if !requested && let Err(error) = &result {
        confirm_before_wait(error, confirm)?;
    }
    result?;
    Err(invalid("stopped review did not reach the authorized handoff"))
}

/// Only the factory invokes this after the native cold-open checks and
/// before any worker starts. No filesystem-only retry can authorize release.
pub(crate) fn adopt(
    params: &Params,
    native: &crate::consensus::Consensus,
    before: &Properties,
    progress: &mut crate::model::stores::gc2_bootstrap::recovery::progress::Recorder<'_>,
    recheck_owner: impl Fn() -> io::Result<()>,
    commit: impl FnOnce(&mut dyn FnMut(&mut Properties) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<bool> {
    let Some(old) = trust::guard(params)? else { return Ok(false) };
    let Some(input) = &old.review else { return Ok(false) };
    if input.adopt.is_none() {
        return Ok(false);
    }
    if old.corrected.is_none() || params.isolated_gc2_profile().is_none_or(|p| p.public_activation_id().is_some()) {
        return Err(invalid("only an installed corrected isolated issuer may adopt"));
    }
    let resuming = old.pending_handoff(before)?;
    let destination = old.interrupted_destination.as_deref().unwrap_or(&old.evidence);
    let archive = input.destination(destination)?;
    let directory = fs::File::open(archive)?;
    let approved = old.approval(input)?;
    if !approved.local_handoff {
        return Err(invalid("independent record approved for review only"));
    }
    let opening = publication(Reader::Opening(native))?;
    let installed = native.virtual_processor.gc2_recovery_publication_v3(opening.tip, opening.generation, None)?;
    if !resuming {
        // After commitment the live management clock belongs to the new
        // generation. pending_history checks the retired predecessor then.
        old.bind_predecessor_clock(before, super::super::super::freshness::now_ms()?)?;
        // Finish only an independently identified, complete interrupted
        // save before freezing the read-only inspection. Never rewrite
        // an original, especially after the handoff batch has committed.
        let reader = Reader::Opening(native);
        remediation::complete_pending(old, params, reader, |block| {
            let (_, receipt) = read_stopped_fault(old, params, reader, opening, installed)?
                .ok_or_else(|| trust::unavailable("selected fault original unavailable during cold recovery"))?;
            pinned_fault_at_acceptance(params, reader, opening.tip, block, receipt)?;
            old.checked_cold_approval()?;
            confirm_installation(native, opening, installed)?;
            Ok(receipt)
        })?;
        confirm_installation(native, opening, installed)?;
    }
    let sources = sources::Sources::capture(old, input, approved)?;
    let window = super::super::super::VERIFIED
        .get()
        .and_then(|v| v.window.as_ref())
        .ok_or_else(|| invalid("missing original recovery window"))?;
    let mut handoff = Some(|target: ManifestV1, authenticated: u64, cut: Publication| {
        confirm_publication(opening, cut)?;
        confirm_installation(native, cut, installed)?;
        trust::mounted::same(&directory, archive)?;
        window.stopped_review_wait(approved.original_end_ms)?;
        let (origin, end) = window.bounds();
        let now = super::super::super::freshness::now_ms()?;
        if now < origin {
            return Err(invalid("recovery window has not started"));
        }
        old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
        let id = (!resuming).then(|| staging::attempt(input, old.manifest, target, before, &old.evidence)).transpose()?;
        let moved = old.interrupted_destination.is_some();
        let stage = staging::prepare(archive, target, id.as_deref(), moved)?;
        let staged = archive.join("staged");

        let confirm_inputs = |original: Option<&Path>| -> io::Result<()> {
            window.stopped_review_wait(approved.original_end_ms)?;
            old.confirm_archives()?;
            if let Some(original) = original {
                sources.confirm_archived(old, input, approved, original)?;
            } else {
                sources.confirm(old, input, approved)?;
            }
            let now = super::super::super::freshness::now_ms()?;
            old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
            confirm_installation(native, cut, installed)
        };
        confirm_inputs(None)?;
        commit(&mut |props| {
            stage.check(archive, &staged)?;
            if resuming {
                if &*props != before
                    || !old.pending_handoff(props)?
                    || props.get(PROTECTED).map(Vec::as_slice) != Some(authenticated.to_le_bytes().as_slice())
                    || props.get(HEAD) != Some(&borsh::to_vec(&target)?)
                    || native.palw_producer_read_generation_v1() != Some(cut.generation)
                {
                    return Err(invalid("interrupted handoff changed during native replay"));
                }
                return confirm_inputs(None);
            }
            if !trust::held_reader(params, props)?
                || props.contains_key(&trust::key(target.generation))
                || target.transition(Some(&old.manifest))? != Decision::Update
            {
                return Err(invalid("recovery requires the unmodified stopped owner"));
            }
            old.verify_local_issuer(props, old.manifest)?;
            old.save_prior(props)?;
            let raw = borsh::to_vec(&target)?;
            let record = receipt(input, old.manifest, target, props, &old.evidence, &staged)?;
            let now = super::super::super::freshness::now_ms()?;
            // The original head and its clocks are still present. Compare
            // the very UTC value about to replace the old observation.
            old.bind_predecessor_clock(props, now)?;
            old.reviewed_time(target, authenticated, now, approved.original_end_ms.min(end))?;
            props.insert(HANDOFF.to_vec(), record);
            props.insert(OBSERVED.to_vec(), now.to_le_bytes().to_vec());
            props.insert(PROTECTED.to_vec(), authenticated.to_le_bytes().to_vec());
            props.insert(trust::key(target.generation), raw.clone());
            props.insert(HEAD.to_vec(), raw);
            if !old.pending_handoff(props)? {
                return Err(invalid("handoff did not bind all prior recoveries"));
            }
            confirm_inputs(None)
        })?;
        // An interrupted batch or either interrupted rename leaves no
        // publishing process. Never repair missing custody from a side file.
        trust::mounted::same(&directory, archive)?;
        confirm_inputs(None)?;
        stage.check(archive, &staged)?;
        confirm_installation(native, cut, installed)?;
        install(destination, archive, &staged, moved, |original, issuer| {
            stage.check(archive, issuer)?;
            confirm_inputs(Some(original))?;
            stage.check(archive, issuer)
        })
    });
    let wait = |params: &Params| {
        if !trust::guard(params)?.is_some_and(|guard| std::ptr::eq(guard, old))
            || !old.is_held()
            || old.published.load(std::sync::atomic::Ordering::Acquire)
        {
            return Err(invalid("lost the stopped predecessor during recovery review"));
        }
        window.stopped_review_wait(approved.original_end_ms)
    };
    // The factory checked the owner at entry. Reopen the original inputs
    // on every retry and after each successful review, before staging.
    // The management batch still checks the owner under its write lock.
    let mut initial = true;
    let mut recheck = || {
        if std::mem::take(&mut initial) {
            return Ok(());
        }
        wait(params)?;
        trust::mounted::same(&directory, archive)?;
        old.confirm_archives()?;
        sources.confirm(old, input, approved)?;
        confirm_installation(native, opening, installed)?;
        recheck_owner()
    };
    progress.retry_stopped_review(&wait, || {
        stopped_attempt(&mut handoff, &mut recheck, |finish| {
            old.replay_selected(params, Reader::Opening(native), |record, authenticated, cut| {
                check_handoff_export(opening, installed, cut, record.target, &record.export)
                    .inspect_err(|_| old.reviewing(Progress::FinalRecheck))?;
                finish(record.target, authenticated, cut)
            })
        })
    })?;
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::super::tests::local;
    use super::*;

    pub(super) fn request(path: &Path, target: ManifestV1) -> Request {
        Request {
            network: target.network.to_string(),
            operator_digest: target.digest().unwrap(),
            record: path.join("record"),
            generation: path.join("generation"),
            manifest: path.join("manifest"),
            generation_sha256: "bb".repeat(32),
            sha256: "aa".repeat(32),
            paid: Hash64::from_u64_word(51),
            adopt: None,
        }
    }

    #[test]
    fn cold_fault_completion_waits_for_the_selected_receipts_own_acceptance_block() {
        use kaspa_consensus_core::{config::params::MAINNET_PARAMS, palw_state_v2::PalwChainStateV2};
        struct ReaderPoint(bool);
        impl ConsensusApi for ReaderPoint {
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (Hash64::from_u64_word(80), Hash64::from_u64_word(70)));
                if self.0 {
                    visit(&PalwChainStateV2::genesis())?;
                }
                Ok(())
            }
        }
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let receipt = trust::persistence::fault_fixture(local(dir.path()).manifest, 70);
        let tip = Hash64::from_u64_word(80);
        let attempt = |block, visit| {
            pinned_fault_at_acceptance(&MAINNET_PARAMS, Reader::Online(&ReaderPoint(visit)), tip, block, receipt).unwrap_err().kind()
        };
        assert_eq!(attempt(tip, true), io::ErrorKind::WouldBlock);
        assert_eq!(attempt(receipt.accepting_block(), false), io::ErrorKind::WouldBlock);
        assert_eq!(attempt(receipt.accepting_block(), true), io::ErrorKind::InvalidData);
    }

    #[test]
    fn retained_fault_reopens_selected_acceptance_and_preserves_a_displaced_stop() {
        use kaspa_consensus_core::config::params::MAINNET_PARAMS;
        struct History {
            selected: Option<bool>,
            wrong_state: bool,
        }
        impl ConsensusApi for History {
            fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
                assert_eq!((low, high), (Hash64::from_u64_word(70), Hash64::from_u64_word(80)));
                self.selected.ok_or(io::ErrorKind::WouldBlock.into())
            }
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!(self.selected, Some(true));
                assert_eq!((tip, block), (Hash64::from_u64_word(80), Hash64::from_u64_word(70)));
                if self.wrong_state {
                    visit(&PalwChainStateV2::genesis())?;
                }
                Ok(())
            }
            fn palw_gc2_read_parent_state_v1(
                &self,
                tip: Hash64,
                child: Hash64,
                visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, child), (Hash64::from_u64_word(80), Hash64::from_u64_word(70)));
                if self.wrong_state {
                    visit(&PalwChainStateV2::genesis())?;
                }
                Ok(())
            }
        }
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(dir.path()).manifest;
        let receipt = trust::persistence::fault_fixture(old, 70);
        let name = format!("{}{}", trust::persistence::FAULT, receipt.accepting_block());
        let raw = borsh::to_vec(&(old, receipt)).unwrap();
        let retained = trust::persistence::check_fault(old, &name, &raw).unwrap();
        let tip = Hash64::from_u64_word(80);
        let review =
            |selected, wrong_state| retained_fault(&MAINNET_PARAMS, Reader::Online(&History { selected, wrong_state }), tip, retained);
        assert_eq!(review(Some(false), true).unwrap(), LocalCause::ConsensusFault);
        assert_eq!(review(None, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for (wrong_state, kind) in [(false, io::ErrorKind::WouldBlock), (true, io::ErrorKind::InvalidData)] {
            assert_eq!(review(Some(true), wrong_state).unwrap_err().kind(), kind);
            let history = History { selected: Some(true), wrong_state };
            assert_eq!(fault_parent(&MAINNET_PARAMS, Reader::Online(&history), tip, retained).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn payment_replay_requires_the_current_recovered_header_time_without_reusing_a_retired_clock() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let mut owner = local(dir.path());
        let target = owner.manifest;
        assert!(owner.confirm_recovered_time(target, 9).is_err());
        owner.clock.lock().unwrap().authenticated = Some(9);
        owner.confirm_recovered_time(target, 9).unwrap();
        assert!(owner.confirm_recovered_time(target, 8).is_err());
        assert_eq!(owner.clock.lock().unwrap().authenticated, Some(9));
        owner.manifest = ManifestV1 { generation: target.generation + 1, previous: target.digest().unwrap(), ..target };
        owner.clock.lock().unwrap().authenticated = Some(10);
        owner.confirm_recovered_time(target, 9).unwrap();
        assert_eq!(owner.clock.lock().unwrap().authenticated, Some(10));
    }

    #[test]
    fn stopped_handoff_requires_the_installed_commitments_of_the_final_payment_export_before_staging() {
        use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;
        use kaspa_consensus_core::api::Gc2ReviewedMaterialsV3;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = local(dir.path()).manifest;
        let h = Hash64::from_u64_word;
        let opening = Publication { tip: h(13), generation: 7, import_epoch: 8 };
        let mut export = ReviewTip {
            block: opening.tip,
            timestamp: 22,
            daa: 23,
            blue: 24,
            utxo: h(15),
            evm: Hash64::default(),
            inner: h(20),
            palw: h(14),
            liabilities: h(21),
            materials: Gc2ReviewedMaterialsV3 { root: h(22), source_references: 1, required_source_pairs: 1 },
            predecessor: target.block,
            schedule: String::new(),
            certified_index: target.roots.authorization_index,
            effective_order: h(17),
            secure_head: h(12),
            confirmed_head: h(11),
        };
        let base = Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: target.roots.policy,
            network: h(9),
            genesis: target.genesis,
            ledger_tip: export.block,
            secure_head: export.secure_head,
            parent_palw_commitment: export.palw,
            parent_utxo_commitment: export.utxo,
            parent_evm_commitment: export.evm,
            effective_order: export.effective_order,
            virtual_binding: h(18),
            certified_index: export.certified_index,
            generation: 3,
        };
        let row = Gc2VirtualSidecarV2 { base, confirmed_head: export.confirmed_head };
        let staged = std::cell::Cell::new(0);
        let mut handoff = Some(|_, _, _| {
            staged.set(staged.get() + 1);
            Ok(())
        });
        for changed in [
            Gc2VirtualSidecarV1 { ledger_tip: target.block, ..base },
            Gc2VirtualSidecarV1 { genesis: h(90), ..base },
            Gc2VirtualSidecarV1 { protocol_profile: h(90), ..base },
            Gc2VirtualSidecarV1 { parent_palw_commitment: export.inner, ..base },
            Gc2VirtualSidecarV1 { parent_utxo_commitment: target.roots.utxo, ..base },
            Gc2VirtualSidecarV1 { parent_evm_commitment: h(90), ..base },
            Gc2VirtualSidecarV1 { certified_index: h(90), ..base },
            Gc2VirtualSidecarV1 { effective_order: h(90), ..base },
            Gc2VirtualSidecarV1 { secure_head: h(90), ..base },
        ] {
            let result = stopped_attempt(
                &mut handoff,
                || Ok(()),
                |finish| {
                    check_handoff_export(opening, Gc2VirtualSidecarV2 { base: changed, ..row }, opening, target, &export)?;
                    finish(target, 9, opening)
                },
            );
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert!(handoff.is_some() && staged.get() == 0);
        }
        let other = Gc2VirtualSidecarV2 { confirmed_head: h(90), ..row };
        assert!(check_handoff_export(opening, other, opening, target, &export).is_err());
        assert!(check_handoff_export(opening, row, Publication { generation: 9, ..opening }, target, &export).is_err());
        assert!(check_handoff_export(opening, row, Publication { import_epoch: 9, ..opening }, target, &export).is_err());
        stopped_attempt(
            &mut handoff,
            || Ok(()),
            |finish| {
                check_handoff_export(opening, row, opening, target, &export)?;
                finish(target, 9, opening)
            },
        )
        .unwrap()
        .unwrap();
        assert!(handoff.is_none() && staged.get() == 1);
        export.evm = h(16);
        assert!(check_handoff_export(opening, row, opening, target, &export).is_err());
        let active = Gc2VirtualSidecarV2 { base: Gc2VirtualSidecarV1 { parent_evm_commitment: export.evm, ..base }, ..row };
        check_handoff_export(opening, active, opening, target, &export).unwrap();
    }

    #[test]
    fn stopped_handoff_reopens_the_owner_after_review_before_any_staging() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::{Wait, generation_changed};
        use std::cell::Cell;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = local(dir.path()).manifest;
        let cut = Publication { tip: target.block, generation: 7, import_epoch: 8 };
        let staged = Cell::new(0);
        let mut handoff = Some(|_, _, _| {
            staged.set(staged.get() + 1);
            Ok(())
        });
        for temporary in [false, true] {
            let reviewed = Cell::new(false);
            let failure = stopped_attempt(
                &mut handoff,
                || {
                    if !reviewed.get() {
                        return Ok(());
                    }
                    if temporary {
                        return Err(Wait::Memory.error("owner read"));
                    }
                    Err(generation_changed("owner replaced during review"))
                },
                |finish| {
                    reviewed.set(true);
                    finish(target, 9, cut)
                },
            )
            .unwrap_err();
            assert_eq!(Wait::classify(&failure), temporary.then_some(Wait::Memory));
            assert!(handoff.is_some());
            assert_eq!(staged.get(), 0);
        }
        // A retry must start at the original read fence and complete a
        // fresh review. Only the final, unchanged owner can enter staging.
        let checks = Cell::new(0);
        stopped_attempt(
            &mut handoff,
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
            |finish| {
                assert_eq!(checks.get(), 1);
                finish(target, 9, cut)
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!((checks.get(), staged.get()), (2, 1));
        assert!(handoff.is_none());
    }

    #[test]
    fn stopped_review_checks_the_same_owner_before_waiting_without_consuming_the_handoff() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use std::cell::Cell;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let target = local(dir.path()).manifest;
        let cut = Publication { tip: target.block, generation: 7, import_epoch: 8 };
        let mut handoff = Some(|_, _, _| Ok(()));
        for (after, expected) in [
            (Publication { import_epoch: 9, ..cut }, None),
            (Publication { generation: 8, ..cut }, None),
            (Publication { tip: Hash64::from_u64_word(1001), ..cut }, None),
            (cut, Some(Wait::Memory)),
        ] {
            let checks = Cell::new(0);
            let error = stopped_attempt(
                &mut handoff,
                || {
                    checks.set(checks.get() + 1);
                    if checks.get() == 1 {
                        return Ok(());
                    }
                    confirm_publication(cut, after)?;
                    Err(Wait::Storage.error("checking owner"))
                },
                |_| Err(Wait::Memory.error("reading original")),
            )
            .unwrap_err();
            assert_eq!(Wait::classify(&error), expected);
            assert_eq!(checks.get(), 2);
            assert!(handoff.is_some());
        }
        let checks = Cell::new(0);
        let interrupted = stopped_attempt(
            &mut handoff,
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
            |_| Err(io::ErrorKind::Interrupted.into()),
        )
        .unwrap_err();
        assert_eq!(interrupted.kind(), io::ErrorKind::Interrupted);
        assert_eq!(checks.get(), 1);
        stopped_attempt(&mut handoff, || Ok(()), |finish| finish(target, 9, cut)).unwrap().unwrap();
        assert!(handoff.is_none());
    }

    #[test]
    fn stopped_handoff_retries_only_reads_and_never_reenters_staging() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        let target = guard.manifest;
        let pin = Publication { tip: target.block, generation: 7, import_epoch: 8 };
        let calls = std::cell::Cell::new(0);
        let mut handoff = Some(|m: ManifestV1, authenticated: u64, cut: Publication| {
            assert_eq!(m, target);
            assert_eq!(authenticated, 9);
            confirm_publication(pin, cut)?;
            calls.set(calls.get() + 1);
            Err(io::ErrorKind::StorageFull.into())
        });
        let failed = stopped_attempt(&mut handoff, || Ok(()), |_| Err(Wait::Memory.error("review read"))).unwrap_err();
        assert_eq!(Wait::classify(&failed), Some(Wait::Memory));
        assert!(handoff.is_some());
        let changed = stopped_attempt(
            &mut handoff,
            || confirm_publication(pin, Publication { import_epoch: 9, ..pin }),
            |_| panic!("stale selected import"),
        )
        .unwrap_err();
        assert_eq!(Wait::classify(&changed), None);
        let path = dir.path().join("original");
        fs::write(&path, b"original").unwrap();
        let original = fs::File::open(&path).unwrap();
        let next = dir.path().join("replacement");
        fs::write(&next, b"original").unwrap();
        fs::rename(&next, &path).unwrap();
        let changed = stopped_attempt(&mut handoff, || trust::mounted::same(&original, &path), |_| panic!("replaced recovery input"))
            .unwrap_err();
        assert_eq!(Wait::classify(&changed), None);
        assert_eq!(calls.get(), 0);
        // Even a normally retryable error is terminal inside the commit.
        let committed = stopped_attempt(&mut handoff, || confirm_publication(pin, pin), |finish| finish(target, 9, pin)).unwrap();
        assert_eq!(Wait::classify(&committed.unwrap_err()), Some(Wait::Storage));
        assert!(handoff.is_none());
        assert!(stopped_attempt(&mut handoff, || Ok(()), |_| panic!("repeated handoff")).is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn selected_payment_review_preserves_header_waits_and_rejects_a_different_cut_on_resume() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        use kaspa_consensus_core::{
            config::params::MAINNET_PARAMS,
            errors::consensus::{ConsensusError, ConsensusResult, HistoryReadV1},
            header::Header,
        };
        struct Pending(HistoryReadV1);
        impl ConsensusApi for Pending {
            fn get_header(&self, _: Hash64) -> ConsensusResult<Arc<Header>> {
                Err(ConsensusError::History(self.0, "payment anchor".into()))
            }
        }

        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        let pin = Publication { tip: guard.manifest.block, generation: 7, import_epoch: 8 };
        for (reason, expected) in [
            (HistoryReadV1::Memory, Some(Wait::Memory)),
            (HistoryReadV1::Storage, Some(Wait::Storage)),
            (HistoryReadV1::Source, None),
            (HistoryReadV1::GenerationChanged, None),
            (HistoryReadV1::InvalidData, None),
        ] {
            let failed = review_attempt(
                &guard,
                false,
                || {
                    assert!(expected.is_some(), "a permanent failure must retain its own diagnosis");
                    confirm_publication(pin, pin)
                },
                || {
                    Point::anchor(guard.manifest, None)
                        .inspect(&guard, &Pending(reason), &MAINNET_PARAMS, pin.tip, |_| Ok(()))
                        .map(drop)
                },
            );
            assert_eq!(Wait::classify(&failed.unwrap_err()), expected);
            assert!(!guard.is_held() && guard.permit().is_err());
        }
        for changed in [
            Publication { generation: 9, ..pin },
            Publication { import_epoch: 10, ..pin },
            Publication { tip: Hash64::from_u64_word(11), ..pin },
        ] {
            let failed = review_attempt::<()>(&guard, true, || confirm_publication(pin, changed), || panic!("stale payment retry"));
            assert_eq!(Wait::classify(&failed.unwrap_err()), None);
        }
        let mut checks = 0;
        review_attempt(
            &guard,
            true,
            || {
                checks += 1;
                confirm_publication(pin, pin)
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(checks, 2);
        assert!(guard.permit().is_err());
        guard.stop("new-stop", b"retained").unwrap();
        assert!(review_attempt::<()>(&guard, true, || panic!("stopped reader"), || panic!("stopped replay")).is_err());
    }

    #[test]
    fn payment_review_does_not_schedule_a_wait_for_a_displaced_writer() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        let pin = Publication { tip: guard.manifest.block, generation: 7, import_epoch: 8 };
        let pending = || Err::<(), _>(Wait::Memory.error("payment replay"));
        for changed in [
            Publication { generation: 9, ..pin },
            Publication { import_epoch: 10, ..pin },
            Publication { tip: Hash64::from_u64_word(11), ..pin },
        ] {
            let failed = review_attempt(&guard, false, || confirm_publication(pin, changed), pending);
            assert_eq!(Wait::classify(&failed.unwrap_err()), None);
        }
        let both = review_attempt(&guard, false, || Err(Wait::Storage.error("publication")), pending);
        assert_eq!(Wait::classify(&both.unwrap_err()), Some(Wait::Memory));
        let interrupted = review_attempt::<()>(&guard, false, || panic!("interrupted"), || Err(io::ErrorKind::Interrupted.into()));
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(guard.permit().is_err());
    }

    #[test]
    fn prior_payment_roots_are_returned_only_after_the_final_publication_check() {
        use std::collections::BTreeMap;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.prepare_initial_issuer().unwrap();
        let h = Hash64::from_u64_word;
        let pin = Publication { tip: h(1), generation: 7, import_epoch: 8 };
        let changed = Publication { import_epoch: 9, ..pin };
        let rejected =
            review_attempt(&guard, false, || confirm_publication(pin, changed), || Ok(BTreeMap::from([(guard.manifest.block, h(2))])));
        assert!(rejected.is_err());
        assert!(guard.selection.prior_root(guard.manifest.block).is_err());
        let retried =
            review_attempt(&guard, true, || confirm_publication(pin, pin), || Ok(BTreeMap::from([(guard.manifest.block, h(3))])))
                .unwrap();
        assert_eq!(retried[&guard.manifest.block], h(3));
        assert!(guard.selection.prior_root(guard.manifest.block).is_err());
        assert!(guard.permit().is_err());
    }

    #[test]
    fn fresh_and_recovered_writers_require_the_confirmed_issuer_and_same_selected_state_before_publication() {
        use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        let issuer = guard.manifest;
        let h = Hash64::from_u64_word;
        let base = Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: issuer.roots.policy,
            network: h(9),
            genesis: issuer.genesis,
            ledger_tip: h(13),
            secure_head: h(12),
            parent_palw_commitment: h(14),
            parent_utxo_commitment: h(15),
            parent_evm_commitment: h(16),
            effective_order: h(17),
            virtual_binding: h(18),
            certified_index: h(19),
            generation: 3,
        };
        let row = Gc2VirtualSidecarV2 { base, confirmed_head: h(11) };
        let selected = |a, b| Ok([(issuer.block, h(11)), (h(11), h(12)), (h(12), h(13))].contains(&(a, b)));
        let installed = writer_prefix(issuer, row.into(), selected).unwrap();
        assert!(writer_prefix(issuer, base.into(), selected).is_err());
        for other in [
            Gc2VirtualSidecarV2 { confirmed_head: h(10), ..row },
            Gc2VirtualSidecarV2 { base: Gc2VirtualSidecarV1 { protocol_profile: h(20), ..base }, ..row },
            Gc2VirtualSidecarV2 { base: Gc2VirtualSidecarV1 { genesis: h(21), ..base }, ..row },
        ] {
            assert!(writer_prefix(issuer, other.into(), selected).is_err());
        }
        let publication = Publication { tip: base.ledger_tip, generation: 7, import_epoch: 8 };
        for recovered in [false, true] {
            let cut = WriterCut { publication, installed, recovered };
            cut.check_state(Some(h(13)), h(14)).unwrap();
            assert!(cut.check_state(None, h(14)).is_err());
            assert!(cut.check_state(Some(h(13)), h(22)).is_err());
            assert!(cut.check_state(Some(h(23)), h(14)).is_err());
            let changed = WriterCut { publication: Publication { tip: h(23), ..publication }, ..cut };
            assert!(changed.check_state(Some(h(23)), h(14)).is_err());
        }
        assert!(guard.permit().is_err());
    }

    #[test]
    fn review_without_matching_explicit_record_and_empty_sibling_cannot_stage() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let guard = local(&root);
        let mut r = request(&root, guard.manifest);
        let evidence = root.join("custody");
        let archive = root.join("archive");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&archive).unwrap();
        assert!(r.destination(&evidence).is_err());
        r.adopt = Some(Adoption { record_sha256: "cc".repeat(32), archive: archive.clone() });
        assert!(r.destination(&evidence).is_err());
        r.adopt.as_mut().unwrap().record_sha256 = r.sha256.clone();
        assert!(r.destination(&archive).is_err());
        assert_eq!(r.destination(&evidence).unwrap(), &archive);
        fs::write(archive.join("original"), b"retained").unwrap();
        assert!(stage_files(&archive, guard.manifest).is_err());
        assert_eq!(fs::read(archive.join("original")).unwrap(), b"retained");
        assert!(!archive.join("staged").exists());
    }

    #[test]
    fn changed_payment_or_stop_after_archival_leaves_the_corrected_owner_staged() {
        check_archived_inputs(false, false);
    }

    #[test]
    fn final_sync_rechecks_the_archived_payment_and_stop_inventory_on_install_and_restart() {
        for resumed in [false, true] {
            check_archived_inputs(true, resumed);
        }
    }

    #[test]
    fn final_sync_resource_failure_cannot_retry_a_consumed_recovery_handoff() {
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let active = root.join("active");
        let archive = root.join("archive");
        fs::create_dir(&active).unwrap();
        fs::create_dir(&archive).unwrap();
        let guard = local(&active);
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        guard.stop_conflict(guard.manifest, ManifestV1 { expires_ms: 19, ..guard.manifest }).unwrap();
        let target = ManifestV1 { generation: 2, previous: guard.operator, ..guard.manifest };
        let staged = stage_files(&archive, target).unwrap();
        let cut = Publication { tip: target.block, generation: 7, import_epoch: 8 };
        let mut commit = Some(|_, _, _| {
            guard.with_drained_writers(|| {
                install(&active, &archive, &staged, false, |original, issuer| {
                    trust::mounted::same(&guard.evidence_owner, original)?;
                    interrupted::check_staged(issuer, target)?;
                    if issuer == active {
                        return Err(Wait::Storage.error("late history read"));
                    }
                    Ok(())
                })
            })
        });
        let result = stopped_attempt(&mut commit, || Ok(()), |finish| finish(target, 9, cut)).unwrap();
        assert_eq!(Wait::classify(&result.unwrap_err()), Some(Wait::Storage));
        assert!(commit.is_none());
        assert!(stopped_attempt(&mut commit, || Ok(()), |_| panic!("repeated install")).is_err());
        assert_eq!(read(&archive.join("original").join(companion::OWNER)).unwrap(), guard.manifest);
        assert_eq!(read(&active.join(companion::OWNER)).unwrap(), target);
        assert!(!staged.exists() && guard.is_held() && guard.permit().is_err());
    }

    fn check_archived_inputs(after_install: bool, resumed: bool) {
        for change in ["intact", "payment", "generation", "cause", "new-stop", "pending", "directory"] {
            let dir = kaspa_database::utils::get_kaspa_tempdir();
            let root = dir.path().canonicalize().unwrap();
            let active = root.join("active");
            let archive = root.join("archive");
            fs::create_dir(&active).unwrap();
            fs::create_dir(&archive).unwrap();
            let mut guard = local(&active);
            guard.seal(true).unwrap();
            guard.publish_companion().unwrap();
            let prior = guard.manifest;
            let rejected = ManifestV1 { expires_ms: 19, ..prior };
            let cause = format!("conflicting-manifest-{}", rejected.digest().unwrap());
            guard.stop_conflict(prior, rejected).unwrap();
            let target = ManifestV1 { generation: 2, previous: guard.operator, ..prior };
            let mut input = request(&root, target);
            input.adopt = Some(Adoption { record_sha256: input.sha256.clone(), archive: archive.clone() });
            guard.source = input.manifest.clone();
            fs::write(&input.manifest, borsh::to_vec(&target).unwrap()).unwrap();
            fs::write(&input.record, b"paid").unwrap();
            fs::write(&input.generation, b"export").unwrap();
            // Test only the retained-file boundary. No decoder or release
            // entry is installed and the fixture cannot authorize adoption.
            let original = Original { sha256: &input.sha256, bytes: 4 };
            let record = Approved {
                old: guard.release,
                corrected: Release { digest: input.operator_digest, ..guard.release },
                local_handoff: false,
                decoder: None,
                record: original,
                generation_sha256: &input.generation_sha256,
                original_end_ms: target.expires_ms,
                paid_reference: input.paid,
                profile: target.roots.policy,
                anchor: target.block,
                state: target.roots.state,
                certified: target.roots.authorization_index,
                liabilities: target.roots.liabilities,
                paid: input.paid,
                causes: &[Cause { name: &cause, original }],
            };
            let staged = stage_files(&archive, target).unwrap();
            if resumed {
                let original = archive.join("original");
                fs::rename(&active, &original).unwrap();
                drop(guard);
                guard = local(&original);
                guard.source = input.manifest.clone();
                guard.held.store(true, std::sync::atomic::Ordering::Release);
            }
            let sources = sources::Sources::capture(&guard, &input, &record).unwrap();
            let mut calls = 0;
            let result = guard.with_drained_writers(|| {
                sources.confirm(&guard, &input, &record)?;
                install(&active, &archive, &staged, resumed, |retained, issuer| {
                    calls += 1;
                    assert_eq!(issuer, if calls == 1 { staged.as_path() } else { active.as_path() });
                    interrupted::check_staged(issuer, target)?;
                    if after_install != (issuer == active) {
                        return sources.confirm_archived(&guard, &input, &record, retained);
                    }
                    let replace = |path: &Path| -> io::Result<()> {
                        let previous = root.join("displaced");
                        fs::rename(path, &previous)?;
                        fs::copy(previous, path)?;
                        Ok(())
                    };
                    match change {
                        "payment" => replace(&input.record)?,
                        "generation" => replace(&input.generation)?,
                        "cause" => replace(&retained.join(&cause))?,
                        "new-stop" => fs::write(retained.join("lost-custody-v1"), b"retained")?,
                        "pending" => guard.custody_loss.store(true, std::sync::atomic::Ordering::Release),
                        "directory" => {
                            fs::rename(retained, root.join("displaced"))?;
                            fs::create_dir(retained)?;
                        }
                        "intact" => (),
                        _ => unreachable!(),
                    }
                    sources.confirm_archived(&guard, &input, &record, retained)
                })
            });
            assert_eq!(calls, if change == "intact" || after_install { 2 } else { 1 });
            assert_eq!(result.is_ok(), change == "intact");
            if change == "intact" || after_install {
                assert!(!staged.exists());
                interrupted::check_staged(&active, target).unwrap();
            } else {
                assert!(!active.exists());
                interrupted::check_staged(&staged, target).unwrap();
            }
            assert!(guard.is_held() && guard.permit().is_err());
        }
    }

    #[test]
    fn cold_handoff_preserves_the_drained_original_and_binds_both_physical_owners() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let root = dir.path().canonicalize().unwrap();
        let evidence = root.join("custody");
        let archive = root.join("archive");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&archive).unwrap();
        let g = local(&evidence);
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        let prior = g.manifest;
        let conflicting = ManifestV1 { expires_ms: 19, ..prior };
        let cause = format!("conflicting-manifest-{}", conflicting.digest().unwrap());
        g.stop_conflict(prior, conflicting).unwrap();
        let target = ManifestV1 { generation: 2, previous: g.operator, ..prior };
        let mut input = request(&root, target);
        input.adopt = Some(Adoption { record_sha256: input.sha256.clone(), archive: archive.clone() });
        let staged = stage_files(&archive, target).unwrap();
        assert_eq!(read(&evidence.join(companion::OWNER)).unwrap(), prior);
        // The staged files cannot masquerade as a live publication lease.
        fs::File::open(staged.join(companion::OWNER)).unwrap().try_lock_shared().unwrap();
        let mut props = Properties::new();
        assert!(receipt(&input, prior, target, &props, &evidence, &staged).is_err());
        props.insert(VERIFIED.to_vec(), b"physical owner".to_vec());
        let record = receipt(&input, prior, target, &props, &evidence, &staged).unwrap();
        props.insert(HANDOFF.to_vec(), record.clone());
        assert!(g.verify_handoff(&props).is_err());
        g.with_drained_writers(|| {
            install(&evidence, &archive, &staged, false, |path, _| trust::mounted::same(&g.evidence_owner, path))
        })
        .unwrap();
        let old = archive.join("original");
        assert_eq!(fs::read(old.join(cause)).unwrap(), borsh::to_vec(&(prior, conflicting)).unwrap());
        assert!(old.join("stopped-v1").is_file());
        assert!(!old.join(HEALTHY).exists());
        assert!(g.permit().is_err());
        assert_eq!(read(&evidence.join(companion::OWNER)).unwrap(), target);
        let reread = |p: &Properties| receipt(&input, prior, target, p, &old, &evidence).unwrap();
        assert_eq!(reread(&props), record);
        let mut other = props.clone();
        other.insert(VERIFIED.to_vec(), b"different owner".to_vec());
        assert_ne!(reread(&other), record);
        let path = evidence.join(companion::OWNER);
        fs::rename(&path, root.join("retired")).unwrap();
        fs::write(path, borsh::to_vec(&target).unwrap()).unwrap();
        assert_ne!(reread(&props), record);
    }
}
