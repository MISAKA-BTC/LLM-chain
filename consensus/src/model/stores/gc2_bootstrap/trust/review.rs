//! RFC-0009 §15.7 local, read-only review. No record codec or activation
//! authority is inferred from an operator-supplied document.
use super::super::recovery::ReviewTip;
use super::{Decision, Guard, Hash64, ManifestV1, Path, PathBuf, Release, companion, fs, invalid, io, read};
use crate::model::stores::gc2_ledger::{Gc2VirtualPublication, Gc2VirtualSidecarV2};
use kaspa_consensus_core::{
    api::{ConsensusApi, Gc2ReviewedMaterialsV3},
    config::{gc2_input::sha256_reader, params::Params},
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_state_v2::PalwChainStateV2,
};
use std::{collections::BTreeSet, io::Read};

mod handoff;
pub(super) use handoff::{Archive, archived, load_history};
pub(crate) use handoff::{adopt, check_recovered_cut, permit_successor, record_successor, recovering};
mod payments;
pub(super) use payments::VerifiedPayments;
mod progress;
mod record;
mod remediation;
mod sources;
pub(super) use progress::Progress;

/// Same local inventory and SHA256 convention as the launch audit. The
/// independently reviewed decoder belongs to the release, not this request.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    network: String,
    pub(crate) record: PathBuf,
    sha256: String,
    pub(crate) manifest: PathBuf,
    pub(crate) generation: PathBuf,
    generation_sha256: String,
    paid: Hash64,
    operator_digest: Hash64,
    #[serde(default)]
    adopt: Option<handoff::Adoption>,
}

impl Request {
    pub(super) fn matches_distribution(&self, old: ManifestV1, current: ManifestV1) -> io::Result<bool> {
        if self.network != old.network.to_string() || current.generation == old.generation || current.digest()? != self.operator_digest
        {
            return Ok(false);
        }
        Ok(current.transition(Some(&old))? == Decision::Update && read(&self.manifest)? == current)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Original<'a> {
    sha256: &'a str,
    bytes: u64,
}

struct Cause<'a> {
    // The original name contains the authenticated notice ID or local
    // custody cause. Never substitute a newly minted cause for a lost one.
    name: &'a str,
    original: Original<'a>,
}

/// Release-reviewed index of exact originals. It cannot be populated by
/// an inventory file, operator override, RPC, BFT result or peer.
#[derive(Clone, Copy)]
struct Approved<'a> {
    old: Release,
    // Compiled release scope, never read from an operator's inventory.
    // Approval for inspection alone must not imply approval to switch.
    local_handoff: bool,
    decoder: Option<record::Decoder>,
    record: Original<'a>,
    corrected: Release,
    generation_sha256: &'a str,
    // The release-reviewed original adoption deadline, never a fresh
    // duration inferred from import time or the availability of this process.
    original_end_ms: u64,
    paid_reference: Hash64,
    profile: Hash64,
    anchor: Hash64,
    state: Hash64,
    certified: Hash64,
    liabilities: Hash64,
    paid: Hash64,
    causes: &'a [Cause<'a>],
}
const APPROVED: &[Approved<'static>] = &[];

// Both the old reader and a corrected build must resolve one and the same
// approved record. Filtering only by their own endpoint can hide a fork at
// the other endpoint, or permit the same digest to mean two different cuts.
fn lookup<'a>(rows: &'a [Approved<'a>], installed: Release, sha256: &str, corrected: bool) -> io::Result<&'a Approved<'a>> {
    // Both manifest digests (including genesis) are in the original
    // record. Match its identity before checking the installed release,
    // as in payments::lookup. Cold evidence completion runs before that
    // payment lookup and must not accept an ambiguous original either.
    let mut matches = rows.iter().filter(|row| row.record.sha256 == sha256);
    let row = matches.next().ok_or_else(|| invalid("no independently approved recovery record"))?;
    let expected = if corrected { row.corrected } else { row.old };
    if matches.next().is_some()
        || expected != installed
        || row.old.network != row.corrected.network
        || row.old.genesis != row.corrected.genesis
        || row.old.digest == row.corrected.digest
        || [row.old.digest, row.corrected.digest].contains(&Hash64::default())
        || rows.iter().any(|other| conflicting_pair((row.old, row.corrected), (other.old, other.corrected)))
    {
        return Err(invalid("ambiguous or mismatched recovery issuer pair"));
    }
    // A release may list several cause records before all of their paid
    // openings have shipped. Check their immutable pins here too, so a
    // partially populated payment index cannot mask a disagreement.
    for other in rows.iter().filter(|other| other.corrected == row.corrected) {
        if (row.profile, row.anchor, row.state, row.certified, row.liabilities, row.paid_reference)
            != (other.profile, other.anchor, other.state, other.certified, other.liabilities, other.paid_reference)
            // A second list of causes for the same physical export may
            // narrow the handoff authority, never reset its original end.
            || (row.generation_sha256 == other.generation_sha256
                && (row.paid, row.original_end_ms) != (other.paid, other.original_end_ms))
        {
            return Err(invalid("independent records disagree on the corrected anchor, paid export or original deadline"));
        }
    }
    Ok(row)
}

// A different record can list other local causes for the same handoff.
// It cannot select a second successor or predecessor. Consecutive records
// may meet at a pin, which must identify the same full release in both.
fn conflicting_pair((old, new): (Release, Release), (from, to): (Release, Release)) -> bool {
    if old.digest == from.digest || new.digest == to.digest {
        return (old, new) != (from, to);
    }
    (old.digest == to.digest && old != to) || (new.digest == from.digest && new != from) || (old == to && new == from)
}

/// A corrected binary may be the only approved distribution still
/// available. The operator pins its new digest and the recovery record.
/// Retain the independently approved predecessor for read-only replay;
/// never derive its release from the manifest supplied by this machine.
pub(super) fn stopped_predecessor(input: &super::Input, installed: Release) -> io::Result<Option<(ManifestV1, Release, fs::File)>> {
    let Some(review) = &input.recovery_review else { return Ok(None) };
    if review.operator_digest != installed.digest {
        // Old binary reviewing a new candidate. The old release still
        // authorizes only the existing, stopped physical reader.
        return Ok(None);
    }
    let path = input.evidence.join(companion::OWNER);
    if path.try_exists()? && read(&path)?.check_pins(installed, input.operator_digest).is_ok() {
        // A malformed review request must not prevent the stopped current
        // owner from reopening in read-only mode.
        return Ok(None);
    }
    let approved = lookup(APPROVED, installed, &review.sha256, true)?;
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(invalid("missing retained original owner"));
    }
    let owner = fs::File::open(&path)?;
    super::mounted::same(&owner, &path)?;
    let prior = approved.predecessor(&input.evidence, &input.manifest, input.operator_digest, review)?;
    super::mounted::same(&owner, &path)?;
    Ok(Some((prior, approved.old, owner)))
}

impl Original<'_> {
    // Return the exact inspected prefix. Notice metadata and local causes
    // must not be parsed from a fresh opening after the digest comparison.
    fn check(&self, path: &Path) -> io::Result<Vec<u8>> {
        let stat = fs::symlink_metadata(path)?;
        if !path.is_absolute() || !stat.is_file() || stat.len() != self.bytes || self.bytes == 0 || self.bytes == u64::MAX {
            return Err(invalid("recovery record type or length differs"));
        }
        let file = fs::File::open(path)?;
        super::mounted::same(&file, path)?;
        let mut stream = (&file).take(self.bytes + 1);
        let mut head = vec![0; self.bytes.min(4097) as usize];
        stream.read_exact(&mut head)?;
        if sha256_reader(head.as_slice().chain(&mut stream))? != self.sha256
            || stream.limit() != 1
            || file.metadata()?.len() != self.bytes
        {
            return Err(invalid("recovery record differs from approved original"));
        }
        super::mounted::same(&file, path)?;
        Ok(head)
    }
}

// Keep the independent record, the checked issuer and its exact physical
// export together until payment reconciliation. A release lookup or an
// operator-supplied digest alone does not establish this observation.
struct CheckedRecord<'a> {
    approved: &'a Approved<'a>,
    target: ManifestV1,
    export: ReviewTip,
}

impl Approved<'_> {
    // A record name alone is insufficient to select its readers. Compare
    // the operator's immutable pins even when the originals are not mounted.
    fn check_request(&self, input: &Request) -> io::Result<()> {
        if input.network != self.old.network.to_string()
            || self.corrected.digest != input.operator_digest
            || self.record.sha256 != input.sha256
            || self.generation_sha256 != input.generation_sha256
            || self.paid != input.paid
            || self.paid == Hash64::default()
        {
            return Err(invalid("recovery request differs from the independently approved release"));
        }
        Ok(())
    }

    fn predecessor(&self, evidence: &Path, source: &Path, operator: Hash64, input: &Request) -> io::Result<ManifestV1> {
        self.check_request(input)?;
        sources::with_cold_inputs(evidence, source, input, || self.read_predecessor(evidence, source, operator, input))
    }

    fn read_predecessor(&self, evidence: &Path, source: &Path, operator: Hash64, input: &Request) -> io::Result<ManifestV1> {
        let prior = read(&evidence.join(companion::OWNER))?;
        let target = read(source)?;
        prior.check_pins(self.old, self.old.digest)?;
        target.check_pins(self.corrected, operator)?;
        if self.old.params != self.corrected.params
            || input.record.starts_with(evidence)
            || input.manifest.starts_with(evidence)
            || input.generation.starts_with(evidence)
            || !input.matches_distribution(prior, target)?
        {
            return Err(invalid("stopped predecessor is outside the corrected release"));
        }
        let marker = evidence.join("stopped-v1");
        if !fs::symlink_metadata(&marker)?.is_file() || evidence.join(super::HEALTHY).try_exists()? {
            return Err(invalid("missing exclusive retained stop marker"));
        }
        let file = fs::File::open(&marker)?;
        super::mounted::same(&file, &marker)?;
        let mut genesis = Vec::new();
        (&file).take(65).read_to_end(&mut genesis)?;
        super::mounted::same(&file, &marker)?;
        if genesis != prior.genesis.as_byte_slice() {
            return Err(invalid("retained recovery marker belongs to another genesis"));
        }
        self.check_record(&input.record, prior, target)?;
        Ok(prior)
    }

    fn check(&self, guard: &Guard, input: &Request) -> io::Result<CheckedRecord<'_>> {
        let target = self.match_originals(guard, input)?;
        let export =
            super::super::recovery::check_review_candidate(&input.generation, self.generation_sha256, &target, self.paid_reference)?;
        // Do not accept a changed set of causes across the generation read.
        if self.match_originals(guard, input)? != target {
            return Err(invalid("recovery originals changed across inspection"));
        }
        Ok(CheckedRecord { approved: self, target, export })
    }

    fn match_originals(&self, guard: &Guard, input: &Request) -> io::Result<ManifestV1> {
        self.check_request(input)?;
        if !guard.is_held()
            || self.old != guard.release
            || input.record.starts_with(&guard.evidence)
            || input.manifest.starts_with(&guard.evidence)
            || input.generation.starts_with(&guard.evidence)
            || input.record == input.manifest
            || input.generation == input.manifest
            || input.record == input.generation
            || [self.paid, self.paid_reference, self.profile, self.anchor, self.state, self.certified, self.liabilities]
                .contains(&Hash64::default())
            || self.causes.is_empty()
        {
            return Err(invalid("unapproved or unscoped recovery review"));
        }
        guard.manifest.check_pins(guard.release, guard.operator)?;
        guard.check_directory()?;
        // When the candidate is the configured distribution, even the
        // first failed candidate check may be the only sighting of a pair.
        let candidate = || {
            if input.manifest == guard.source && guard.reviews_live_distribution() {
                guard.stopped_distribution()
            } else {
                read(&input.manifest)
            }
        };
        let target = candidate()?;
        self.check_record(&input.record, guard.manifest, target)?;
        target.check_pins(self.corrected, input.operator_digest)?;
        if target.transition(Some(&guard.manifest))? != Decision::Update {
            return Err(invalid("recovery anchor or approved commitments differ"));
        }
        let mut names = BTreeSet::new();
        for item in self.causes {
            let name = item.name;
            if !names.insert(name) || !valid_cause(name) {
                return Err(invalid("unknown or duplicate approved stop cause"));
            }
            let path = guard.evidence.join(name);
            let bytes = item.original.check(&path)?;
            if let Some(id) = name.strip_prefix("notice-") {
                use borsh::BorshDeserialize;
                let mut f = bytes.as_slice();
                let old = ManifestV1::deserialize_reader(&mut f)?;
                let cause = Hash64::deserialize_reader(&mut f)?;
                if old != guard.manifest || cause.to_string() != id {
                    return Err(invalid("notice ID or protected origin differs"));
                }
            } else {
                check_local_cause(guard.manifest, name, &bytes)?;
            }
        }
        let mut stopped = false;
        let mut owner = false;
        for entry in fs::read_dir(&guard.evidence)? {
            let entry = entry?;
            let file = entry.file_name();
            let name = file.to_str().ok_or_else(|| invalid("noncanonical recovery evidence"))?;
            if !entry.file_type()?.is_file() {
                return Err(invalid("unknown recovery evidence type"));
            }
            match name {
                "stopped-v1" if guard.same_marker(&entry.path())? => stopped = true,
                companion::OWNER if read(&entry.path())? == guard.manifest => owner = true,
                _ if super::persistence::incomplete(name) => {
                    guard.reviewing(Progress::IncompleteOriginal);
                    return Err(super::unavailable("reacquire the exact interrupted safety original"));
                }
                _ if names.remove(name) => (),
                _ => return Err(invalid("incomplete recovery cause list or foreign evidence")),
            }
        }
        if let Some((release, original)) = &guard.corrected {
            if *release != self.corrected || !owner {
                return Err(invalid("corrected reader lost its original stopped owner"));
            }
            super::mounted::same(original, &guard.evidence.join(companion::OWNER))?;
        }
        if !stopped || !owner || !names.is_empty() {
            return Err(invalid("missing stop marker, prior issuer or original cause"));
        }
        guard.check_directory()?;
        self.check_record(&input.record, guard.manifest, target)?;
        if candidate()? != target {
            return Err(invalid("recovery candidate changed"));
        }
        // paid is a commitment in the approved record; ManifestV1 has no
        // independent paid field. It cannot be treated as replay evidence.
        Ok(target)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalCause {
    ConsensusFault,
    LostCustody,
    LegacyConflict,
    ConflictPair,
}

fn check_local_cause(pin: ManifestV1, name: &str, bytes: &[u8]) -> io::Result<LocalCause> {
    if bytes.len() > 4096 {
        return Err(invalid("oversized local stop cause"));
    }
    if name.starts_with(super::persistence::FAULT) {
        super::persistence::check_fault(pin, name, bytes)?;
        return Ok(LocalCause::ConsensusFault);
    }
    if let Some(id) = name.strip_prefix("conflicting-manifest-") {
        let (old, rejected): (ManifestV1, ManifestV1) = borsh::from_slice(bytes)?;
        if old == pin
            && rejected != old
            && rejected.network == pin.network
            && rejected.genesis == pin.genesis
            && rejected.generation == pin.generation
            && rejected.digest()?.to_string() == id
            && borsh::to_vec(&(old, rejected))? == bytes
        {
            // A tuple decoder alone does not check the individual manifest
            // versions or mandatory fields enforced at distribution time.
            ManifestV1::decode(&borsh::to_vec(&rejected)?)?;
            return Ok(LocalCause::ConflictPair);
        }
    } else {
        let original = ManifestV1::decode(bytes)?;
        match name {
            "lost-custody-v1" if original == pin => return Ok(LocalCause::LostCustody),
            "conflicting-generation"
                if (original.network, original.genesis, original.generation) == (pin.network, pin.genesis, pin.generation) =>
            {
                // This historical writer did not retain both originals.
                // Do not reinterpret another pair as its missing member.
                return Ok(LocalCause::LegacyConflict);
            }
            _ => (),
        }
    }
    Err(invalid("local stop cause is not bound to the protected origin"))
}

pub(super) fn retained_local_cause(pin: ManifestV1, name: &str, bytes: &[u8]) -> bool {
    check_local_cause(pin, name, bytes).is_ok()
}

pub(super) fn conflict_pair(pin: ManifestV1, name: &str, bytes: &[u8]) -> io::Result<()> {
    if check_local_cause(pin, name, bytes)? != LocalCause::ConflictPair {
        return Err(invalid("pending source is not a complete distribution conflict"));
    }
    Ok(())
}

pub(super) fn valid_cause(name: &str) -> bool {
    if matches!(name, "lost-custody-v1" | "conflicting-generation") {
        return true;
    }
    let Some(id) = name
        .strip_prefix("notice-")
        .or_else(|| name.strip_prefix("conflicting-manifest-"))
        .or_else(|| name.strip_prefix(super::persistence::FAULT))
    else {
        return false;
    };
    id.parse::<Hash64>().is_ok_and(|v| v != Hash64::default() && v.to_string() == id)
}

/// Only retained-notice verification may open the old origin during the
/// factory's unpublished, isolated handoff. No writer or relay uses this pin.
pub(crate) fn retained_notice_anchor(params: &Params) -> io::Result<Option<ManifestV1>> {
    let Some(guard) = super::guard(params)? else { return Ok(None) };
    if !guard.published.load(std::sync::atomic::Ordering::Acquire) {
        if params.isolated_gc2_profile().is_none_or(|p| p.public_activation_id().is_some()) {
            return Err(super::unavailable("unpublished notice review requires isolated recovery"));
        }
        guard.checked_cold_approval()?;
    }
    Ok(Some(guard.manifest))
}

// A local inventory is a prerequisite for selected replay. It cannot
// attest payment, authorize a handoff or supply a substitute commitment.
struct ReviewInputs {
    checked: CheckedRecord<'static>,
    originals: sources::Sources,
    paid: payments::Opening<'static>,
}

impl Guard {
    fn approval(&self, input: &Request) -> io::Result<&'static Approved<'static>> {
        let record = lookup(APPROVED, self.release, &input.sha256, false)?;
        record.check_request(input)?;
        if self.corrected.as_ref().is_some_and(|(release, _)| *release != record.corrected) {
            return Err(invalid("installed corrected issuer differs from approved recovery pair"));
        }
        Ok(record)
    }

    // A stopped original reader can encounter the same interrupted save
    // before the corrected factory is installed. Resolve only the approved
    // notice, even if the payment reader or full export is not mounted yet.
    // This path cannot review a remedy, let alone switch the issuer.
    pub(super) fn retained_notice_pin(&self, params: &Params, id: Hash64) -> io::Result<(&'static str, u64)> {
        if !params.is_paid_devnet()
            || params
                .isolated_gc2_profile()
                .is_none_or(|profile| profile.public_activation_id().is_some() || profile.id() != self.manifest.roots.policy)
        {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.notice_pin_from(id, APPROVED)
    }

    fn notice_pin_from<'a>(&self, id: Hash64, rows: &'a [Approved<'a>]) -> io::Result<(&'a str, u64)> {
        if !self.custody_stopped() || !self.reviews_live_distribution() {
            return Err(super::unavailable("only the published stopped predecessor may reacquire a notice"));
        }
        let input = self.review.as_ref().ok_or_else(|| super::unavailable("missing independent review for notice recovery"))?;
        let approved = lookup(rows, self.release, &input.sha256, false)?;
        let name = format!("notice-{id}");
        let cause = approved.causes.iter().find(|item| item.name == name).ok_or_else(|| invalid("unapproved notice original"))?;
        self.manifest.check_pins(self.release, self.operator)?;
        let distributed = self.stopped_distribution()?;
        if distributed.digest()? != approved.corrected.digest
            || approved.predecessor(&self.evidence, &self.source, input.operator_digest, input)? != self.manifest
        {
            return Err(super::unavailable("notice recovery requires the approved distribution and stopped owner"));
        }
        Ok((cause.original.sha256, cause.original.bytes))
    }

    // Reopen the exact stopped owner and approved distribution before any
    // cold evidence maintenance or read of the unpublished predecessor.
    fn checked_cold_approval(&self) -> io::Result<&'static Approved<'static>> {
        let input = self.review.as_ref().ok_or_else(|| invalid("missing cold recovery request"))?;
        if self.corrected.is_none() || input.adopt.is_none() || !self.is_held() {
            return Err(invalid("cold evidence review requires a stopped corrected reader"));
        }
        input.destination(self.interrupted_destination.as_deref().unwrap_or(&self.evidence))?;
        let approved = self.approval(input)?;
        if !approved.local_handoff
            || approved.predecessor(&self.evidence, &self.source, input.operator_digest, input)? != self.manifest
        {
            return Err(invalid("unapproved cold review of the stopped origin"));
        }
        self.manifest.check_pins(approved.old, self.operator)?;
        drop(self.drained_issuer()?);
        Ok(approved)
    }

    fn review_inputs(&self, input: &Request) -> io::Result<ReviewInputs> {
        self.reviewing(Progress::Approval);
        let approved = self.approval(input)?;
        self.reviewing(Progress::PaymentBinding);
        let paid = payments::independent(approved)?;
        self.reviewing(Progress::PhysicalInputs);
        let originals = sources::Sources::capture(self, input, approved)?;
        self.reviewing(Progress::Originals);
        let checked = approved.check(self, input)?;
        self.reviewing(Progress::PaymentBinding);
        paid.preflight(self, checked.target, payments::PaymentCut::from_approved(approved, &checked.export))?;
        Ok(ReviewInputs { checked, originals, paid })
    }

    pub(super) fn review_originals(&self) -> io::Result<()> {
        let Some(input) = &self.review else { return Ok(()) };
        let ReviewInputs { checked: CheckedRecord { approved, target, .. }, originals, .. } = self.review_inputs(input)?;
        self.reviewing(Progress::RetainedIssuer);
        self.stopped_origin(target)?;
        originals.confirm(self, input, approved)?;
        self.reviewing(Progress::AwaitReader);
        kaspa_core::warn!(
            "[gc2-bootstrap] recovery originals matched; issuer held pending selected replay and payment reconciliation"
        );
        Ok(())
    }
}

// One immutable installation per replay, including retired approvals.
// The execution settings are shared, but each pair keeps its own verifier
// versions. A later release does not reissue retired payment approvals.
struct ReplaySettings<'a> {
    params: &'a Params,
    id: kaspa_consensus_core::Hash,
    schedule: String,
    profile: super::Gc2Profile,
}

impl<'a> ReplaySettings<'a> {
    fn installed(params: &'a Params) -> io::Result<Self> {
        let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        if profile.public_activation_id().is_some() {
            return Err(super::unavailable("payment recovery requires the isolated installation"));
        }
        Ok(Self { params, id: params.consensus_params_id(), schedule: params.consensus_schedule_id().to_string(), profile })
    }

    fn check(&self, old: ManifestV1, target: ManifestV1, approved: &Approved<'_>, export: &ReviewTip) -> io::Result<()> {
        if old.verifier != approved.old.verifier
            || target.verifier != approved.corrected.verifier
            || old.params != self.id
            || target.params != self.id
            || old.roots.policy != self.profile.id()
            || target.roots.policy != self.profile.id()
            || !self.profile.active_at(target.daa)
            || !self.profile.active_at(export.daa)
        {
            return Err(super::unavailable("review needs the corrected staged profile"));
        }
        let bootstrap = &self.profile.manifest().bootstrap;
        check_export_settings(export, &self.schedule, bootstrap.block, bootstrap.blue_score)
    }
}

// The generation reader verifies the pinned file and its roots. As with
// a fresh generation import, the installed reader supplies these pins.
fn check_export_settings(export: &ReviewTip, schedule: &str, predecessor: Hash64, blue: u64) -> io::Result<()> {
    if export.schedule != schedule || export.predecessor != predecessor || export.blue <= blue {
        return Err(super::unavailable("reviewed export differs from the installed schedule or bootstrap predecessor"));
    }
    Ok(())
}

#[derive(PartialEq, Eq, Debug, Copy, Clone)]
struct Publication {
    tip: Hash64,
    generation: u64,
    import_epoch: u64,
}

fn confirm_publication(before: Publication, after: Publication) -> io::Result<()> {
    if before != after {
        return Err(super::unavailable("recovery publication changed"));
    }
    Ok(())
}

// The cold factory holds an actual native owner. An online diagnostics
// reader, including every trait object, always requires running workers.
#[derive(Clone, Copy)]
pub(super) enum Reader<'a> {
    Online(&'a dyn ConsensusApi),
    Opening(&'a crate::consensus::Consensus),
}

impl<'a> Reader<'a> {
    pub(super) fn api(self) -> &'a dyn ConsensusApi {
        match self {
            Self::Online(native) => native,
            Self::Opening(native) => native,
        }
    }

    fn ancestor(self, low: Hash64, high: Hash64) -> io::Result<bool> {
        match self {
            Self::Online(native) => native.palw_gc2_checked_ancestor_v1(low, high),
            Self::Opening(native) => native.virtual_processor.gc2_recovery_ancestor_v3(low, high),
        }
    }

    // A stopped issuer can have persisted its original branch, then
    // lost the remainder of the header. Reopen the same inner PALW root
    // that gc2_validate_notice_v3 recorded there. A remote observation
    // cannot substitute for this reference or clear a local hold.
    pub(super) fn notice_reference(self, checkpoint: Hash64, branch: Hash64) -> io::Result<Hash64> {
        let cut = publication(self)?;
        continuity([checkpoint, branch, cut.tip], |a, b| self.ancestor(a, b))?;
        let root = self.read_route(|native| {
            let mut visited = false;
            let mut reference = None;
            native.palw_tb1_read_schedule_state(cut.tip, branch, &mut |state| {
                reference = None;
                if std::mem::replace(&mut visited, true) || state.last_point().map(|p| p.block) != Some(branch) {
                    return Err(invalid("unexpected or repeated retained notice observation"));
                }
                reference = Some(state.state_root());
                Ok(())
            })?;
            reference.filter(|h| *h != Hash64::default()).ok_or_else(|| super::unavailable("missing retained notice history"))
        })?;
        confirm_publication(cut, publication(self)?)?;
        Ok(root)
    }

    // A single notice can span several route walks. Their progress
    // counters start independently, so drain each long segment before
    // replaying the native C1 check. Only the latter can verify a notice.
    pub(super) fn notice_route(
        self,
        checkpoint: Hash64,
        branch: Hash64,
        read: impl FnMut(&dyn ConsensusApi) -> io::Result<()>,
    ) -> io::Result<()> {
        match self {
            Self::Online(_) => self.read_route(read),
            Self::Opening(_) => {
                cold_notice_route(checkpoint, branch, || publication(self), |a, b| self.ancestor(a, b), || self.read_route(read))
            }
        }
    }

    // Each attempt owns its observations. Only a completed point or edge
    // may be appended to the review, never a partial callback result.
    fn read_route<T>(self, mut read: impl FnMut(&dyn ConsensusApi) -> io::Result<T>) -> io::Result<T> {
        match self {
            Self::Online(native) => read(native),
            Self::Opening(native) => native.virtual_processor.gc2_recovery_route_v3(|| read(native)),
        }
    }
}

fn cold_notice_route(
    checkpoint: Hash64,
    branch: Hash64,
    mut selected: impl FnMut() -> io::Result<Publication>,
    ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    verify: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let before = selected()?;
    continuity([checkpoint, branch, before.tip], ancestor)?;
    verify()?;
    confirm_publication(before, selected()?)
}

fn publication(reader: Reader<'_>) -> io::Result<Publication> {
    observe_publication(reader.api(), |generation| match reader {
        Reader::Online(live) if live.is_consensus_in_transitional_ibd_state() => {
            Err(super::unavailable("online recovery reader is not ready"))
        }
        Reader::Opening(cold) => cold.gc2_cold_review_ready(generation),
        Reader::Online(_) => Ok(()),
    })
}

// A generation comparison alone cannot detect replacement of the import
// session. Sample it again after the selected read and readiness check.
fn observe_publication(native: &dyn ConsensusApi, ready: impl FnOnce(u64) -> io::Result<()>) -> io::Result<Publication> {
    let generation = native.palw_producer_read_generation_v1().ok_or_else(|| super::unavailable("missing selected generation"))?;
    let before = native.pruning_import_status().map_err(|_| super::unavailable("missing import owner"))?;
    let tip = native.get_checked_sink_v1().map_err(|e| e.into_history_io_v1())?;
    ready(generation)?;
    let after = native.pruning_import_status().map_err(|_| super::unavailable("missing import owner"))?;
    let import_epoch = checked_import_epoch(before, after)?;
    if native.palw_producer_read_generation_v1() != Some(generation) {
        return Err(super::unavailable("recovery generation in transition"));
    }
    Ok(Publication { tip, generation, import_epoch })
}

fn checked_import_epoch(
    before: (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
    after: (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
) -> io::Result<u64> {
    if before.0.epoch != after.0.epoch {
        return Err(super::unavailable("recovery import changed during publication read"));
    }
    for (session, stable) in [&before, &after] {
        if !*stable || session.active.is_some() || session.utxos_started || session.utxos_imported {
            return Err(super::unavailable("recovery import in transition"));
        }
    }
    Ok(before.0.epoch)
}

// A portable DB identity alone does not establish the currently pinned
// origin after a recovery. Never substitute a secure or latest point for
// the confirmed head, or a still-unpublished reader for a live owner.
pub(crate) fn check_published_prefix(
    params: &Params,
    row: Gc2VirtualPublication,
    selected: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
    accepted: impl Fn(Hash64, Hash64) -> io::Result<bool>,
    installed: impl FnOnce(Gc2VirtualSidecarV2) -> io::Result<()>,
) -> io::Result<()> {
    let owner = super::guard(params)?.ok_or_else(|| super::unavailable("missing pinned GC2 owner"))?;
    check_live_prefix(owner, row, &accepted, |expected| {
        if owner.archived.is_some() || !owner.history.is_empty() {
            let state = selected.ok_or_else(|| super::unavailable("missing recovered writer state"))?;
            check_selected_writer(owner, params, expected, state, &accepted)?;
        }
        installed(expected)
    })
}

pub(super) fn check_selected_writer(
    owner: &Guard,
    params: &Params,
    expected: Gc2VirtualSidecarV2,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    accepted: impl Fn(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<payments::FeeChanges> {
    let tip = expected.base.ledger_tip;
    let point = state.last_point().ok_or_else(|| invalid("missing selected writer point"))?;
    if point.block != tip || palw_committed_state_root_v2(state, params) != expected.base.parent_palw_commitment {
        return Err(invalid("published recovery payments belong to another selected state"));
    }
    owner.check_writer_state(state, params, owner.manifest)?;
    // Keep one receipt inventory for the entire selected publication,
    // just as during a cold review. An overlap can repeat a payment, but
    // a different archive cannot spend its fee input or reuse its tx.
    let mut settlements = payments::Settlements::default();
    let archives = owner.history.iter().chain(owner.archived.iter());
    for archive in archives.clone() {
        archive.live_payments()?.bind(&mut settlements, |block| owner.selection.prior_root(block))?;
    }
    for archive in archives {
        archive.live_payments()?.check(state, tip, &accepted, &mut settlements)?;
    }
    if owner.archived.is_some() || !owner.history.is_empty() {
        let verified = owner.selection.payments()?;
        verified.check_opened(tip, point.daa_score, || state.state_root())?;
        verified.check(&settlements, tip, &accepted)?;
    }
    let changes = settlements.fee_changes()?;
    settlements.confirm(tip, accepted)?;
    Ok(changes)
}

fn check_live_prefix(
    owner: &Guard,
    row: Gc2VirtualPublication,
    accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    installed: impl FnOnce(Gc2VirtualSidecarV2) -> io::Result<()>,
) -> io::Result<()> {
    if !owner.published.load(std::sync::atomic::Ordering::Acquire) || owner.is_held() {
        return Err(super::unavailable("GC2 checkpoint owner is not live"));
    }
    let result = writer_prefix(owner.manifest, row, accepted).and_then(installed);
    // A concurrent stop or loss of payment custody vetoes the read even
    // when the DB still describes the same generation and confirmed tip.
    owner.recheck_live_custody()?;
    result
}

// Opening readers do not yet hold a writer lease. They must establish
// the same confirmed origin as a live checkpoint before acquiring one.
pub(super) fn writer_prefix(
    issuer: ManifestV1,
    row: Gc2VirtualPublication,
    accepted: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<Gc2VirtualSidecarV2> {
    let Gc2VirtualPublication::Confirmed(current) = row else {
        return Err(super::unavailable("GC2 checkpoint needs a confirmed publication"));
    };
    if row.genesis != issuer.genesis || row.protocol_profile != issuer.roots.policy {
        return Err(invalid("GC2 writer publication belongs to another issuer profile"));
    }
    progress::confirmed_prefix(issuer.block, current.confirmed_head, row.secure_head, row.ledger_tip, accepted)?;
    Ok(current)
}

fn continuity<const N: usize>(points: [Hash64; N], mut ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>) -> io::Result<()> {
    for pair in points.windows(2) {
        if pair[0] != pair[1] && !ancestor(pair[0], pair[1])? {
            return Err(invalid("recovery points do not share selected history"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Materials {
    Protected(Hash64),
    Export(Gc2ReviewedMaterialsV3),
}

impl Materials {
    fn check(
        self,
        protected: impl FnOnce() -> io::Result<Hash64>,
        export: impl FnOnce() -> io::Result<Gc2ReviewedMaterialsV3>,
    ) -> io::Result<()> {
        let matched = match self {
            Self::Protected(expected) => protected()? == expected,
            Self::Export(expected) => export()? == expected,
        };
        if !matched {
            return Err(invalid("reviewed retained sources differ from the protected originals"));
        }
        Ok(())
    }
}

// A point is provisional until the native reader has confirmed its owner
// and epoch. Never let a partial visit or a second state contribute to
// the same set of obligations. An empty read is distinct from a read of
// an actual state containing no incident.
fn read_state_once<T>(
    native: &dyn ConsensusApi,
    tip: Hash64,
    block: Hash64,
    check: impl FnOnce(&PalwChainStateV2) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let mut check = Some(check);
    let mut completed = None;
    native.palw_tb1_read_schedule_state(tip, block, &mut |state| {
        completed = None;
        let inspect = check.take().ok_or_else(|| invalid("multiple recovery histories for one point"))?;
        completed = Some(inspect(state)?);
        Ok(())
    })?;
    if check.is_none() && completed.is_none() {
        return Err(invalid("recovery reader discarded a rejected history"));
    }
    Ok(completed)
}

struct Point {
    block: Hash64,
    blue: u64,
    daa: u64,
    clock: Option<u64>,
    utxo: Hash64,
    evm: Hash64,
    palw: Hash64,
    inner: Option<Hash64>,
    liabilities: Hash64,
    materials: Materials,
}

impl Point {
    fn anchor(m: ManifestV1, inner: Option<Hash64>) -> Self {
        Self {
            block: m.block,
            blue: m.position,
            daa: m.daa,
            clock: Some(m.rate_clock_ms),
            utxo: m.roots.utxo,
            evm: m.roots.evm,
            palw: m.roots.state,
            inner,
            liabilities: m.roots.liabilities,
            materials: Materials::Protected(m.roots.materials),
        }
    }

    fn export(export: &ReviewTip) -> Self {
        Self {
            block: export.block,
            blue: export.blue,
            daa: export.daa,
            clock: None,
            utxo: export.utxo,
            evm: export.evm,
            palw: export.palw,
            inner: Some(export.inner),
            liabilities: export.liabilities,
            materials: Materials::Export(export.materials),
        }
    }

    fn check_native_execution(&self, state: &PalwChainStateV2, params: &Params) -> io::Result<()> {
        self.check_execution(
            state.last_point().map(|p| (p.block, p.blue_score, p.daa_score)),
            state.state_root(),
            palw_committed_state_root_v2(state, params),
        )
    }

    fn check_execution(&self, point: Option<(Hash64, u64, u64)>, inner: Hash64, commitment: Hash64) -> io::Result<()> {
        if point != Some((self.block, self.blue, self.daa)) || self.inner.is_some_and(|root| inner != root) || commitment != self.palw
        {
            return Err(invalid("selected recovery execution differs from reviewed history"));
        }
        Ok(())
    }

    fn inspect<T>(
        &self,
        guard: &Guard,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        check: impl FnOnce(&PalwChainStateV2) -> io::Result<T>,
    ) -> io::Result<(u64, T)> {
        let header = native.get_header(self.block).map_err(|e| e.into_history_io_v1())?;
        if header.hash != self.block
            || kaspa_consensus_core::hashing::header::hash(&header) != self.block
            || header.daa_score != self.daa
            || header.blue_score != self.blue
            || header.utxo_commitment != self.utxo
            || header.evm_commitment_root != self.evm
        {
            return Err(invalid("selected recovery header or UTXO/EVM commitment differs"));
        }
        let observation = read_state_once(native, tip, self.block, |state| {
            self.check_native_execution(state, params)?;
            if super::super::liability_stream(state, None)?.0 != self.liabilities
                || (self.clock.is_some() && state.selected_rate_clock_ms()? != self.clock)
            {
                return Err(invalid("selected recovery clock or liabilities differ"));
            }
            guard.check_review_state(state, params)?;
            check(state)
        })?;
        let observation = observation.ok_or_else(|| super::unavailable("selected recovery history unavailable"))?;
        self.materials
            .check(|| native.gc2_review_materials_v3(tip, self.block), || native.gc2_review_material_inventory_v3(tip, self.block))?;
        Ok((header.timestamp, observation))
    }
}

impl Guard {
    /// The old signer marker may still have a reader holding a permit from
    /// before the stop. Do not block publication of new evidence or retain
    /// its lock over history reads. A held marker issues no new permits.
    fn drained_issuer(&self) -> io::Result<(fs::File, fs::File)> {
        self.check_directory()?;
        let marker = self.evidence.join("stopped-v1");
        let file = fs::File::open(&marker)?;
        file.try_lock().map_err(io::Error::from)?;
        super::mounted::same(&file, &marker)?;
        let mut genesis = Vec::new();
        (&file).take(65).read_to_end(&mut genesis)?;
        if !self.is_held() || genesis != self.manifest.genesis.as_byte_slice() || !self.same_marker(&marker)? {
            return Err(invalid("stopped signer custody differs from its original marker"));
        }
        // Both readers must observe a drained, matching prior issuer.
        // The corrected build also retains that exact descriptor across passes.
        let path = self.evidence.join(companion::OWNER);
        let owner = fs::File::open(&path)?;
        owner.try_lock().map_err(io::Error::from)?;
        super::mounted::same(&owner, &path)?;
        let mut encoded = Vec::new();
        (&owner).take(2049).read_to_end(&mut encoded)?;
        if ManifestV1::decode(&encoded)? != self.manifest {
            return Err(invalid("previous publication differs from the recovered origin"));
        }
        self.remember_issuer(&owner)?;
        super::mounted::same(&file, &marker)?;
        self.check_directory()?;
        Ok((file, owner))
    }

    fn check_pending_custody(&self) -> io::Result<()> {
        if self.custody_loss.load(std::sync::atomic::Ordering::Acquire) {
            self.reviewing(Progress::IncompleteOriginal);
            return Err(super::unavailable("pending local custody-loss evidence"));
        }
        Ok(())
    }

    // The marker drains companion processes. Node permits use a distinct
    // reader lock, which can outlive withdrawal of the owner's file lease.
    // Never wait for either while holding the other, or publish an assessment
    // while a deferred custody-loss cause has yet to be persisted.
    fn with_drained_writers(&self, inspect: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let _writers = self.writers.try_write().map_err(|_| super::unavailable("issuer signer or evidence writer active"))?;
        self.check_pending_custody()?;
        // Distribution observation takes its clock before waiting for
        // writers. A blocked observer or unsaved cause must veto this cut,
        // without inverting that lock order.
        if !self.clock.try_lock().map_err(|_| super::unavailable("distribution observation active"))?.pending_conflicts.is_empty() {
            self.reviewing(Progress::IncompleteOriginal);
            return Err(super::unavailable("pending distribution conflict original"));
        }
        let _leases = self.drained_issuer()?;
        // A notice can have revoked the issuer without yet creating the
        // first intent. Freeze its inventory before the final rescan and
        // keep it frozen through any authorized custody move.
        let _inventory =
            self.incident_inventory(super::Inventory::Review).inspect_err(|_| self.reviewing(Progress::IncompleteOriginal))?;
        inspect()
    }

    // Only the published observer may retain newly encountered pairs.
    // A corrected reader may already be resuming a committed move.
    fn reviews_live_distribution(&self) -> bool {
        self.corrected.is_none() && self.published.load(std::sync::atomic::Ordering::Acquire)
    }

    fn stopped_distribution(&self) -> io::Result<ManifestV1> {
        if !self.reviews_live_distribution() {
            drop(self.drained_issuer()?);
            return read(&self.source);
        }
        // Use the observer's lock order. Keep the inventory through the
        // save, but release the marker before the stop writer drains it.
        let mut clock = self.clock.lock().map_err(|_| super::unavailable("bootstrap clock unavailable"))?;
        let _inventory = self.incident_inventory(super::Inventory::Distribution)?;
        drop(self.drained_issuer()?);
        let distributed = read(&self.source)?;
        self.retain_distribution_conflict(&mut clock, distributed)?;
        Ok(distributed)
    }

    fn stopped_origin(&self, target: ManifestV1) -> io::Result<ManifestV1> {
        // A conflicting original still present on the configured distribution
        // path is not remedied by naming another file in the review request.
        let distributed = self.stopped_distribution()?;
        if distributed != self.manifest && distributed != target {
            return Err(super::unavailable("independent distribution conflict remains unresolved"));
        }
        Ok(distributed)
    }

    fn reviewed_time(&self, target: ManifestV1, authenticated: u64, now: u64, original_end: u64) -> io::Result<()> {
        let mut clock = self.clock.lock().map_err(|_| super::unavailable("bootstrap clock unavailable"))?;
        let high_water = clock.high_water;
        clock.high_water = high_water.max(now);
        // The new origin must be fresh. Do not require the prior, read-only
        // origin to remain usable for adoption or renew its old window.
        target.bootstrap_until(authenticated, now, high_water, original_end)?;
        Ok(())
    }

    /// A read-only cross-check against the active selected history, never a
    /// clearance. A changed rule profile requires its own staged executor.
    pub(super) fn review_selected(&self, params: &Params, native: &dyn ConsensusApi) -> io::Result<()> {
        if self.review.is_none() {
            return Ok(());
        }
        self.replay_selected(params, Reader::Online(native), |_, _, _| {
            Err(super::unavailable("read-only review cannot release a stopped issuer"))
        })
    }

    fn replay_selected(
        &self,
        params: &Params,
        reader: Reader<'_>,
        on_resolved: impl FnOnce(&CheckedRecord<'_>, u64, Publication) -> io::Result<()>,
    ) -> io::Result<()> {
        let native = reader.api();
        let input = self.review.as_ref().ok_or_else(|| invalid("missing local recovery record"))?;
        let ReviewInputs { checked: CheckedRecord { approved, target, export }, originals, paid } = self.review_inputs(input)?;
        self.reviewing(Progress::CorrectedProfile);
        let settings = ReplaySettings::installed(params)?;
        settings.check(self.manifest, target, approved, &export)?;
        self.reviewing(Progress::SelectedHistory);
        let cut = publication(reader)?;
        self.reviewing(Progress::RetainedIssuer);
        self.stopped_origin(target)?;
        self.reviewing(Progress::SelectedHistory);
        continuity([self.manifest.block, target.block, export.block, cut.tip], |a, b| reader.ancestor(a, b))?;
        // An opaque approved digest cannot substitute for the original
        // appointment, C1, accepted position or admissible-parent replay.
        self.reviewing(Progress::Notices);
        let remaining = remediation::recheck(self, approved, target, export.block, cut, params, reader)?;
        self.reviewing(Progress::Payments);
        let replay = paid.replay(self, target, approved, &export, cut, params, reader)?;
        let new_ms = replay.authenticated;
        // An independently approved snapshot cannot override a selected
        // consensus fault. This verifier has no activated recovery exception.
        self.reviewing(Progress::PriorPayments);
        let mut later = payments::Settlements::default();
        let roots = payments::PaymentCut::from_approved(approved, &export).roots();
        later.bind_replay(paid.points(self.manifest, target, roots, export.daa)?, replay.prior_root, paid.payments)?;
        let mut inherited: Vec<payments::Inherited<'_>> = self.inherited_external(&settings, reader, cut, &mut later)?;
        inherited.push(replay.installed_rows());
        self.reviewing(Progress::Obligations);
        // The inherited archive walk may have reopened other points.
        // Bind obligations to the exact post-state used for the payment
        // replay, not just another observation of the same block ID.
        let reviewed = Point::export(&export);
        let visited = read_state_once(native, cut.tip, cut.tip, |state| {
            reviewed.check_native_execution(state, params)?;
            self.check_writer_state(state, params, target)?;
            for external in &inherited {
                external.inherited(state, &mut later)?;
            }
            Ok(())
        })?;
        self.reviewing(Progress::PhysicalInputs);
        originals.confirm(self, input, approved)?;
        self.reviewing(Progress::Obligations);
        if visited.is_none() {
            return Err(super::unavailable("review changed across selected replay"));
        }
        // This stopped reader must not publish observations as writer
        // authority. The cold factory will reopen them on its own cut.
        drop(later.open_payment_points(self, reader, cut, &inherited)?);
        drop(inherited);
        later.confirm(cut.tip, |a, b| reader.ancestor(a, b))?;
        self.reviewing(Progress::Distribution);
        // An old source may be retained for investigation, but it cannot
        // serve as a new independent distribution. Do not infer cause
        // remediation from the operator's candidate or a newer tip.
        if self.stopped_origin(target)? != target {
            return Err(super::unavailable("independent distribution has not pinned the corrected origin"));
        }
        self.reviewed_time(target, new_ms, super::super::freshness::now_ms()?, approved.original_end_ms)?;
        self.reviewing(Progress::CertificateSet);
        progress::compare(&export, cut, |tip, generation, index, order, secure, confirmed| match reader {
            Reader::Online(live) => live.gc2_review_generation_v3(tip, generation, index, order, secure, confirmed),
            Reader::Opening(cold) => cold.gc2_review_reopened_generation(tip, generation, index, order, secure, confirmed),
        })?;
        self.reviewing(Progress::ConfirmedAnchor);
        progress::confirmed_anchor(target.block, &export, |a, b| reader.ancestor(a, b))?;
        confirm_publication(cut, publication(reader)?)?;
        // Don't let an old binary attest a corrected generation, even
        // when the releases happen to use the same verifier version.
        self.reviewing(Progress::CorrectedProfile);
        if self.corrected.as_ref().map(|(r, _)| *r) != Some(approved.corrected) {
            return Err(super::unavailable("only the installed corrected verifier can review a remedy"));
        }
        self.reviewing(Progress::PaidCommitment);
        let recomputed = replay.verify(publication(reader)?)?;
        // Reverify the exact marker and cause list after the last native
        // read. The owner may have received an additional fault mid-review.
        self.reviewing(Progress::FinalRecheck);
        let final_record = approved.check(self, input)?;
        if final_record.target != target || final_record.export != export || self.stopped_origin(target)? != target {
            return Err(super::unavailable("recovery originals changed after certificate review"));
        }
        self.reviewed_time(target, new_ms, super::super::freshness::now_ms()?, approved.original_end_ms)?;
        let final_cut = publication(reader)?;
        confirm_publication(cut, final_cut)?;
        // While drained, compare only metadata for the release-bounded list.
        // The evidence directory alone cannot detect an in-place rewrite or
        // a replaced external original. Keep hashing and history reads outside.
        self.with_drained_writers(|| {
            self.confirm_archives()?;
            originals.confirm(self, input, approved)?;
            if native.palw_producer_read_generation_v1() != Some(cut.generation) {
                return Err(super::unavailable("recovery publication changed during issuer drain"));
            }
            originals.confirm_directory(self, approved)?;
            let (authenticated, reason) = remaining.conclude(&final_record, recomputed, final_cut)?;
            self.reviewing(reason);
            let Some(authenticated) = authenticated else {
                return Err(super::unavailable("no independent all-cause clearance for the corrected generation"));
            };
            on_resolved(&final_record, authenticated, final_cut)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::local;
    use super::*;

    #[test]
    fn recovery_reader_does_not_retain_partial_or_repeated_observations() {
        struct Attempt {
            visits: usize,
            changed: bool,
        }
        impl ConsensusApi for Attempt {
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (Hash64::from_u64_word(22), Hash64::from_u64_word(13)));
                let state = PalwChainStateV2::genesis();
                for _ in 0..self.visits {
                    let _ = visit(&state);
                }
                if self.changed {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            }
        }
        let h = Hash64::from_u64_word;
        let read = |visits, changed, fail| {
            let mut calls = 0;
            let observed = read_state_once(&Attempt { visits, changed }, h(22), h(13), |_| {
                calls += 1;
                if fail {
                    return Err(invalid("interrupted observation"));
                }
                Ok(None::<Hash64>)
            });
            assert_eq!(calls, visits.min(1));
            observed
        };
        assert_eq!(read(0, false, false).unwrap(), None);
        assert_eq!(read(1, false, false).unwrap(), Some(None));
        assert_eq!(read(1, true, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for (visits, fail) in [(1, true), (2, true), (2, false)] {
            assert_eq!(read(visits, false, fail).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn inherited_payments_require_the_reviewed_export_execution_even_at_the_same_tip() {
        let h = Hash64::from_u64_word;
        let reviewed = Point::export(&ReviewTip {
            block: h(2),
            timestamp: 1,
            daa: 17,
            blue: 8,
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
        });
        let point = Some((h(2), 8, 17));
        reviewed.check_execution(point, h(5), h(6)).unwrap();
        for changed in [None, Some((h(1), 8, 17)), Some((h(2), 9, 17)), Some((h(2), 8, 18))] {
            assert!(reviewed.check_execution(changed, h(5), h(6)).is_err());
        }
        assert!(reviewed.check_execution(point, h(9), h(6)).is_err());
        assert!(reviewed.check_execution(point, h(5), h(9)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_busy_conflict_save_retries_the_same_pair_after_distribution_advances_and_blocks_handoff() {
        use sha2::{Digest, Sha256};
        use std::sync::atomic::Ordering;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let files = kaspa_database::utils::get_kaspa_tempdir();
        let mut g = local(dir.path());
        g.source = files.path().join("distribution");
        g.seal(true).unwrap();
        g.publish_companion().unwrap();
        g.published.store(true, Ordering::Release);
        g.stop("first", b"other stop").unwrap();
        let rejected = ManifestV1 { expires_ms: g.manifest.expires_ms + 1, ..g.manifest };
        let pair = borsh::to_vec(&(g.manifest, rejected)).unwrap();
        let name = format!("conflicting-manifest-{}", rejected.digest().unwrap());
        let intent = g.evidence.join(format!("pending-v1-{name}"));
        let digest = Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&pair).finalize();
        fs::write(&intent, digest).unwrap();
        let busy = fs::File::open(&intent).unwrap();
        busy.try_lock().unwrap();
        fs::write(&g.source, borsh::to_vec(&rejected).unwrap()).unwrap();
        g.clock.lock().unwrap().last_check = None;
        assert!(g.observe_idle().is_err());
        assert_eq!(g.clock.lock().unwrap().pending_conflicts, [rejected]);
        assert!(!g.evidence.join(&name).exists());
        assert!(g.with_drained_writers(|| panic!("unfinished incident reached handoff")).is_err());
        assert_eq!(*g.review_progress.lock().unwrap(), Progress::IncompleteOriginal);
        let other = ManifestV1 { expires_ms: g.manifest.expires_ms + 2, ..g.manifest };
        fs::write(&g.source, borsh::to_vec(&other).unwrap()).unwrap();
        g.clock.lock().unwrap().last_check = None;
        assert!(g.observe_idle().is_err());
        let other_path = g.evidence.join(format!("conflicting-manifest-{}", other.digest().unwrap()));
        assert_eq!(fs::read(other_path).unwrap(), borsh::to_vec(&(g.manifest, other)).unwrap());
        assert_eq!(g.clock.lock().unwrap().pending_conflicts, [rejected]);
        let successor = ManifestV1 { generation: g.manifest.generation + 1, previous: g.operator, ..g.manifest };
        fs::write(&g.source, borsh::to_vec(&successor).unwrap()).unwrap();
        drop(busy);
        assert_eq!(g.observe_idle().unwrap().0, super::super::Observation::Held);
        assert!(g.clock.lock().unwrap().pending_conflicts.is_empty());
        assert_eq!(fs::read(g.evidence.join(&name)).unwrap(), pair);
        assert!(!intent.exists());
        assert_eq!(fs::read(g.evidence.join("first")).unwrap(), b"other stop");
        assert!(g.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stopped_review_keeps_a_transient_distribution_conflict_between_daily_reads() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let files = kaspa_database::utils::get_kaspa_tempdir();
        let mut observer = local(dir.path());
        observer.source = files.path().join("distribution");
        observer.seal(true).unwrap();
        observer.publish_companion().unwrap();
        let old = observer.manifest;
        let first = ManifestV1 { expires_ms: 19, ..old };
        observer.stop_conflict(old, first).unwrap();
        let target = ManifestV1 { generation: old.generation + 1, previous: observer.operator, ..old };
        let rejected = ManifestV1 { expires_ms: 18, ..old };
        let original = |row: ManifestV1| observer.evidence.join(format!("conflicting-manifest-{}", row.digest().unwrap()));
        let before = observer.clock.lock().unwrap().last_check;
        fs::write(&observer.source, borsh::to_vec(&rejected).unwrap()).unwrap();

        let mut cold = local(dir.path());
        cold.source = observer.source.clone();
        cold.held.store(true, std::sync::atomic::Ordering::Release);
        assert!(cold.stopped_origin(target).is_err());
        assert!(!original(rejected).exists());
        let lease = cold.incident_inventory(super::super::Inventory::Review).unwrap();
        assert!(observer.stopped_origin(target).is_err());
        assert!(!original(rejected).exists());
        drop(lease);

        assert!(observer.stopped_origin(target).is_err());
        fs::write(&observer.source, borsh::to_vec(&target).unwrap()).unwrap();
        assert_eq!(observer.stopped_origin(target).unwrap(), target);
        assert_eq!(observer.clock.lock().unwrap().last_check, before);
        for row in [first, rejected] {
            assert_eq!(fs::read(original(row)).unwrap(), borsh::to_vec(&(old, row)).unwrap());
        }
        assert!(observer.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn missing_distribution_can_only_resume_a_pinned_stopped_reader() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let files = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(dir.path());
        let mut input = super::super::Input {
            manifest: files.path().join("offline"),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            recovery_history: Vec::new(),
            recovery_review: None,
            notice_archive: None,
        };
        let open = super::super::idle::for_start;
        let owner = g.evidence.join(companion::OWNER);
        g.seal(true).unwrap();
        let bytes = borsh::to_vec(&g.manifest).unwrap();
        fs::write(&owner, &bytes).unwrap();
        assert!(open(&input, g.release).is_err());
        g.stop("lost-custody-v1", &bytes).unwrap();
        assert_eq!(open(&input, g.release).unwrap(), (g.manifest, true));
        input.operator_digest = Hash64::from_u64_word(99);
        assert!(open(&input, g.release).is_err());
        input.operator_digest = g.operator;
        fs::write(&input.manifest, b"invalid").unwrap();
        assert!(open(&input, g.release).is_err());
        fs::remove_file(&input.manifest).unwrap();
        fs::remove_file(owner).unwrap();
        assert!(open(&input, g.release).is_err());
        assert!(g.permit().is_err());
    }

    #[test]
    fn corrected_distribution_can_reopen_only_the_stopped_old_owner_for_review() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let files = kaspa_database::utils::get_kaspa_tempdir();
        let g = local(dir.path());
        g.seal(true).unwrap();
        fs::write(g.evidence.join(companion::OWNER), borsh::to_vec(&g.manifest).unwrap()).unwrap();
        g.stop("lost-custody-v1", &borsh::to_vec(&g.manifest).unwrap()).unwrap();
        let next = ManifestV1 { generation: g.manifest.generation + 1, previous: g.operator, ..g.manifest };
        let path = files.path().join("distributed");
        fs::write(&path, borsh::to_vec(&next).unwrap()).unwrap();
        let mut input = super::super::Input {
            manifest: path.clone(),
            operator_digest: g.operator,
            evidence: g.evidence.clone(),
            notice_archive: None,
            recovery_history: Vec::new(),
            recovery_review: Some(Request {
                adopt: None,
                network: g.manifest.network.to_string(),
                manifest: path,
                operator_digest: next.digest().unwrap(),
                record: files.path().join("record"),
                sha256: "aa".repeat(32),
                generation: files.path().join("generation"),
                generation_sha256: "bb".repeat(32),
                paid: g.operator,
            }),
        };
        let open = super::super::idle::for_start;
        assert_eq!(open(&input, g.release).unwrap(), (g.manifest, true));
        assert!(g.approval(input.recovery_review.as_ref().unwrap()).is_err());
        input.recovery_review.as_mut().unwrap().operator_digest = g.operator;
        assert!(open(&input, g.release).is_err());
        input.recovery_review.as_mut().unwrap().operator_digest = next.digest().unwrap();
        fs::remove_file(g.evidence.join("stopped-v1")).unwrap();
        assert!(open(&input, g.release).is_err());
        assert!(g.permit().is_err());
    }

    #[test]
    fn stopped_review_rechecks_original_freshness_and_never_renews_the_old_anchor() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        let target = ManifestV1 { issued_ms: 30, expires_ms: 50, ..guard.manifest };
        assert!(guard.reviewed_time(target, 30, 29, 45).is_err());
        guard.reviewed_time(target, 30, 34, 45).unwrap();
        assert!(guard.reviewed_time(target, 30, 33, 45).is_err());
        assert!(guard.reviewed_time(target, 30, 45, 45).is_err());
        assert!(guard.reviewed_time(target, 30, 44, 45).is_err());
        assert_eq!(guard.manifest.expires_ms, 20);
    }

    #[cfg(unix)]
    #[test]
    fn recovery_rejects_a_live_distribution_conflict_and_replaced_stop_marker() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let outer = kaspa_database::utils::get_kaspa_tempdir();
        let mut guard = local(dir.path());
        guard.source = outer.path().join("current");
        guard.seal(true).unwrap();
        let raw = borsh::to_vec(&guard.manifest).unwrap();
        guard.stop("lost-custody-v1", &raw).unwrap();
        let target = ManifestV1 { generation: guard.manifest.generation + 1, previous: guard.operator, ..guard.manifest };
        let rejected = ManifestV1 { expires_ms: 19, ..guard.manifest };
        fs::write(&guard.source, borsh::to_vec(&rejected).unwrap()).unwrap();
        assert!(guard.stopped_origin(target).is_err());
        fs::write(&guard.source, &raw).unwrap();
        assert!(guard.stopped_origin(target).is_err());
        let issuer = guard.evidence.join(companion::OWNER);
        fs::write(&issuer, &raw).unwrap();
        let held = fs::File::open(&issuer).unwrap();
        held.try_lock().unwrap();
        assert!(guard.stopped_origin(target).is_err());
        drop(held);
        guard.stopped_origin(target).unwrap();
        let path = guard.evidence.join("stopped-v1");
        fs::rename(&path, guard.evidence.join("former-marker")).unwrap();
        fs::write(&path, guard.manifest.genesis.as_byte_slice()).unwrap();
        assert!(guard.stopped_origin(target).is_err());
        assert!(guard.permit().is_err());
    }

    #[test]
    fn recovery_conflict_cannot_substitute_a_newer_generation_or_another_rejected_original() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(d.path()).manifest;
        let other = ManifestV1 { expires_ms: old.expires_ms + 1, ..old };
        let name = format!("conflicting-manifest-{}", other.digest().unwrap());
        assert_eq!(check_local_cause(old, &name, &borsh::to_vec(&(old, other)).unwrap()).unwrap(), LocalCause::ConflictPair);
        assert_eq!(
            check_local_cause(old, "conflicting-generation", &borsh::to_vec(&old).unwrap()).unwrap(),
            LocalCause::LegacyConflict
        );
        let malformed = ManifestV1 { version: 9, ..other };
        let malformed_name = format!("conflicting-manifest-{}", malformed.digest().unwrap());
        assert!(check_local_cause(old, &malformed_name, &borsh::to_vec(&(old, malformed)).unwrap()).is_err());
        let wrong = ManifestV1 { generation: old.generation + 1, ..other };
        let new_name = format!("conflicting-manifest-{}", wrong.digest().unwrap());
        let raw = borsh::to_vec(&(old, wrong)).unwrap();
        assert!(check_local_cause(old, &name, &raw).is_err());
        assert!(check_local_cause(old, &new_name, &raw).is_err());
        assert!(check_local_cause(old, "lost-custody-v1", &borsh::to_vec(&other).unwrap()).is_err());
        assert!(check_local_cause(old, "conflicting-generation", &borsh::to_vec(&wrong).unwrap()).is_err());
    }

    #[test]
    fn corrected_reader_never_issues_and_requires_the_drained_old_owner_and_marker() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let external = kaspa_database::utils::get_kaspa_tempdir();
        let mut q = local(d.path());
        let next = ManifestV1 { generation: 2, previous: q.operator, ..q.manifest };
        q.source = external.path().join("corrected");
        fs::write(&q.source, borsh::to_vec(&next).unwrap()).unwrap();
        q.seal(true).unwrap();
        let owner = q.evidence.join(companion::OWNER);
        let bytes = borsh::to_vec(&q.manifest).unwrap();
        fs::write(&owner, &bytes).unwrap();
        q.stop("lost-custody-v1", &bytes).unwrap();
        let mut reader = local(d.path());
        reader.source = q.source.clone();
        reader.corrected = Some((Release { digest: next.digest().unwrap(), ..q.release }, fs::File::open(&owner).unwrap()));
        // A fresh process cannot rely on the old AtomicBool.
        assert!(reader.is_held());
        assert!(reader.permit().is_err());
        assert!(reader.publish_companion().is_err());
        let lease = fs::File::open(&owner).unwrap();
        lease.try_lock().unwrap();
        assert!(reader.stopped_origin(next).is_err());
        drop(lease);
        reader.stopped_origin(next).unwrap();
        // A drained old issuer alone cannot supply the unpublished read pin.
        assert!(reader.checked_cold_approval().is_err());
        fs::remove_file(&owner).unwrap();
        assert!(reader.stopped_origin(next).is_err());
        fs::write(&owner, &bytes).unwrap();
        assert!(reader.stopped_origin(next).is_err());
        assert!(reader.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stopped_distribution_and_recovery_exclude_each_other_without_consuming_a_busy_daily_check() {
        use std::sync::atomic::Ordering;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let files = kaspa_database::utils::get_kaspa_tempdir();
        let mut observer = local(dir.path());
        observer.source = files.path().join("distribution");
        observer.seal(true).unwrap();
        observer.publish_companion().unwrap();
        observer.stop_conflict(observer.manifest, ManifestV1 { expires_ms: 19, ..observer.manifest }).unwrap();
        let reviewer = local(dir.path());
        reviewer.held.store(true, Ordering::Release);

        let rejected = ManifestV1 { expires_ms: 18, ..observer.manifest };
        fs::write(&observer.source, borsh::to_vec(&rejected).unwrap()).unwrap();
        let original = observer.evidence.join(format!("conflicting-manifest-{}", rejected.digest().unwrap()));
        observer.clock.lock().unwrap().last_check = None;
        reviewer
            .with_drained_writers(|| {
                assert!(observer.observe_idle().is_err());
                assert!(observer.clock.try_lock().unwrap().last_check.is_none());
                assert!(!original.exists());
                Ok(())
            })
            .unwrap();

        // The inverse order also vetoes a stale approval, before the
        // rejected pair has a file that a directory rescan could find.
        let observing = observer.incident_inventory(super::super::Inventory::Distribution).unwrap();
        assert!(reviewer.with_drained_writers(|| panic!("stale approval")).is_err());
        drop(observing);
        assert!(observer.observe_idle().is_err());
        assert_eq!(fs::read(original).unwrap(), borsh::to_vec(&(observer.manifest, rejected)).unwrap());
        assert!(observer.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn final_review_excludes_a_second_custody_recorder_without_losing_its_pending_stop() {
        use std::sync::atomic::Ordering;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        guard.stop_conflict(guard.manifest, ManifestV1 { expires_ms: 19, ..guard.manifest }).unwrap();
        let worker = local(dir.path());
        worker.held.store(true, Ordering::Release);
        worker.custody_loss.store(true, Ordering::Release);
        let loss = worker.evidence.join("lost-custody-v1");
        let mut candidate = local(dir.path());
        candidate.manifest.expires_ms += 1;
        let pair = worker.evidence.join(format!("conflicting-manifest-{}", candidate.manifest.digest().unwrap()));
        guard
            .with_drained_writers(|| {
                assert_eq!(candidate.stop_conflict(guard.manifest, candidate.manifest).unwrap_err().kind(), io::ErrorKind::WouldBlock);
                assert!(candidate.is_held() && !pair.exists());
                assert_eq!(worker.record_publication_loss().unwrap_err().kind(), io::ErrorKind::WouldBlock);
                worker.prepare_stopped_reader();
                assert!(worker.custody_loss.load(Ordering::Acquire));
                assert!(!loss.exists() && !worker.evidence.join("pending-v1-lost-custody-v1").exists());
                Ok(())
            })
            .unwrap();
        let saving = worker.incident_inventory(super::super::Inventory::Maintenance).unwrap();
        assert!(guard.with_drained_writers(|| panic!("concurrent custody save")).is_err());
        drop(saving);
        assert!(candidate.stop_conflict(guard.manifest, candidate.manifest).unwrap());
        assert_eq!(fs::read(pair).unwrap(), borsh::to_vec(&(guard.manifest, candidate.manifest)).unwrap());
        worker.persist_custody_loss().unwrap();
        assert_eq!(fs::read(loss).unwrap(), borsh::to_vec(&worker.manifest).unwrap());
        assert!(!worker.custody_loss.load(Ordering::Acquire) && worker.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn notice_admission_excludes_both_final_readers_before_its_intent_exists() {
        use std::sync::atomic::Ordering;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        guard.stop_conflict(guard.manifest, ManifestV1 { expires_ms: 19, ..guard.manifest }).unwrap();
        let reopened = local(dir.path());
        reopened.held.store(true, Ordering::Release);
        let id = Hash64::from_u64_word(17);
        let name = format!("notice-{id}");
        let early = || -> io::Result<Vec<u8>> {
            assert!(!guard.evidence.join(format!("pending-v1-{name}")).exists());
            // The node writer and both file leases have already drained.
            // Only the new observation can veto the two final inspections.
            drop(guard.drained_issuer()?);
            for reader in [&guard, &reopened] {
                assert!(reader.with_drained_writers(|| panic!("stale approval")).is_err());
                assert_eq!(*reader.review_progress.lock().unwrap(), Progress::IncompleteOriginal);
            }
            let _other_notice = reopened.incident_inventory(super::super::Inventory::Notice)?;
            Ok(b"header".to_vec())
        };
        assert!(guard.stop_notice_original(id, b"body", |_| early()).unwrap());
        reopened
            .with_drained_writers(|| {
                assert!(fs::File::open(&guard.evidence)?.try_lock_shared().is_err());
                assert_eq!(fs::read(guard.evidence.join(&name))?, b"headerbody");
                Ok(())
            })
            .unwrap();
        assert!(guard.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn withdrawn_issuer_remains_identifiable_without_retaining_its_publication_lock() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let guard = local(dir.path());
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        let marker = guard.evidence.join(super::super::HEALTHY);
        let owner = guard.evidence.join(companion::OWNER);
        let published = fs::File::open(&owner).unwrap();
        assert!(published.try_lock_shared().is_err());
        guard.stop("lost-custody-v1", &borsh::to_vec(&guard.manifest).unwrap()).unwrap();
        assert!(!marker.exists());
        let stopped = guard.evidence.join("stopped-v1");
        let reader = fs::File::open(&stopped).unwrap();
        reader.try_lock_shared().unwrap();
        assert!(guard.drained_issuer().is_err());
        drop(reader);
        let signer = guard.writers.read().unwrap();
        assert!(guard.with_drained_writers(|| panic!()).is_err());
        drop(signer);
        guard.custody_loss.store(true, std::sync::atomic::Ordering::Release);
        assert!(guard.with_drained_writers(|| panic!()).is_err());
        guard.persist_custody_loss().unwrap();
        guard
            .with_drained_writers(|| {
                assert!(guard.writers.try_read().is_err());
                assert!(published.try_lock_shared().is_err());
                assert!(fs::File::open(&stopped).unwrap().try_lock_shared().is_err());
                Ok(())
            })
            .unwrap();
        published.try_lock_shared().unwrap();
        assert!(guard.with_drained_writers(|| panic!()).is_err());
        // Failure to drain the second lease must release the first.
        fs::File::open(&stopped).unwrap().try_lock_shared().unwrap();
        drop(published);
        guard.with_drained_writers(|| Ok(())).unwrap();
        fs::remove_file(&owner).unwrap();
        fs::write(&owner, borsh::to_vec(&guard.manifest).unwrap()).unwrap();
        assert!(guard.drained_issuer().is_err());
        assert!(guard.permit().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn live_checkpoint_requires_the_published_anchor_confirmed_in_the_same_physical_view() {
        use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(dir.path());
        let h = Hash64::from_u64_word;
        let base = Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: q.manifest.roots.policy,
            network: h(9),
            genesis: q.manifest.genesis,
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
        let current = Gc2VirtualSidecarV2 { base, confirmed_head: h(11) };
        let row = Gc2VirtualPublication::Confirmed(current);
        let accepted = |a, b| Ok([(q.manifest.block, h(11)), (h(11), h(12)), (h(12), h(13))].contains(&(a, b)));
        q.seal(true).unwrap();
        assert!(check_live_prefix(&q, row, |_, _| panic!(), |_| panic!()).is_err());
        q.publish_companion().unwrap();
        assert!(check_live_prefix(&q, base.into(), |_, _| panic!(), |_| panic!()).is_err());
        let behind = Gc2VirtualSidecarV2 { confirmed_head: h(10), ..current };
        assert!(check_live_prefix(&q, behind.into(), accepted, |_| panic!()).is_err());
        assert!(check_live_prefix(&q, row, accepted, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(!q.is_held());
        check_live_prefix(&q, row, accepted, |stored| {
            assert_eq!(stored, current);
            Ok(())
        })
        .unwrap();
        assert!(
            check_live_prefix(&q, row, accepted, |_| {
                q.stop_conflict(q.manifest, ManifestV1 { expires_ms: 19, ..q.manifest })?;
                Ok(())
            })
            .is_err()
        );
        assert!(q.permit().is_err());
    }

    #[test]
    fn cold_notice_reacquires_both_routes_and_accepts_only_a_complete_replay_on_one_cut() {
        use super::super::super::recovery::availability::Wait;
        let h = Hash64::from_u64_word;
        let cut = Publication { tip: h(3), generation: 7, import_epoch: 11 };
        let mut walked = Vec::new();
        let error = cold_notice_route(
            h(1),
            h(2),
            || Ok(cut),
            |a, b| {
                walked.push((a, b));
                if b == cut.tip { Err(Wait::Storage.error("notice history held")) } else { Ok(true) }
            },
            || panic!("missing branch to selected tip"),
        )
        .unwrap_err();
        assert_eq!(Wait::classify(&error), Some(Wait::Storage));
        assert_eq!(walked, [(h(1), h(2)), (h(2), cut.tip)]);
        for after in
            [Publication { tip: h(4), ..cut }, Publication { generation: 8, ..cut }, Publication { import_epoch: 12, ..cut }, cut]
        {
            walked.clear();
            let mut cuts = [cut, after].into_iter();
            let mut checked = 0;
            let result = cold_notice_route(
                h(1),
                h(2),
                || Ok(cuts.next().unwrap()),
                |a, b| {
                    walked.push((a, b));
                    Ok(true)
                },
                || {
                    checked += 1;
                    Ok(())
                },
            );
            assert_eq!(walked, [(h(1), h(2)), (h(2), cut.tip)]);
            assert_eq!(checked, 1);
            assert_eq!(result.is_ok(), after == cut);
        }
        assert!(cold_notice_route(h(1), h(2), || Ok(cut), |_, _| Ok(false), || panic!("stale branch")).is_err());
        assert!(cold_notice_route(h(1), h(2), || Ok(cut), |_, _| Ok(true), || Err(invalid("changed C1"))).is_err());
    }

    #[test]
    fn selected_review_requires_old_target_export_and_tip_on_one_history() {
        let h = Hash64::from_u64_word;
        let points = [h(1), h(2), h(3), h(4)];
        let mut visited = Vec::new();
        continuity(points, |a, b| {
            visited.push((a, b));
            Ok(true)
        })
        .unwrap();
        assert_eq!(visited, [(h(1), h(2)), (h(2), h(3)), (h(3), h(4))]);
        for point in points.into_iter().take(3) {
            assert!(continuity(points, |a, _| Ok(a != point)).is_err());
        }
        assert_eq!(continuity(points, |_, _| Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        continuity([h(3); 4], |_, _| panic!()).unwrap();
    }

    #[test]
    fn selected_read_rejects_import_turnover_during_the_same_generation() {
        use kaspa_consensus_core::pruning::{PruningImportSessionStateV1, PruningImportSessionV1};
        let clear = (PruningImportSessionStateV1 { epoch: 7, ..Default::default() }, true);
        assert_eq!(checked_import_epoch(clear.clone(), clear.clone()).unwrap(), 7);
        for transition in [
            (clear.0.clone(), false),
            (PruningImportSessionStateV1 { epoch: 8, ..clear.0.clone() }, true),
            (PruningImportSessionStateV1 { utxos_started: true, ..clear.0.clone() }, true),
            (PruningImportSessionStateV1 { utxos_imported: true, ..clear.0.clone() }, true),
            (
                PruningImportSessionStateV1 {
                    active: Some(PruningImportSessionV1 { point: Hash64::from_u64_word(7), epoch: 7 }),
                    ..clear.0.clone()
                },
                true,
            ),
        ] {
            assert!(checked_import_epoch(clear.clone(), transition.clone()).is_err());
            assert!(checked_import_epoch(transition, clear.clone()).is_err());
        }
    }

    fn generation_fixture(target: ManifestV1, paid: Hash64) -> serde_json::Value {
        use crate::model::stores::{
            palw_class_carriage::PALW_CLASS_CARRIAGE_SCHEMA_VERSION, palw_state_v2::PALW_STATE_V2_STORE_SCHEMA_VERSION,
        };
        let h = Hash64::from_u64_word;
        serde_json::json!({
            "version": 1, "dbVersion": 10, "stateSchema": PALW_STATE_V2_STORE_SCHEMA_VERSION,
            "classSchema": PALW_CLASS_CARRIAGE_SCHEMA_VERSION,
            "exporter": {"packageVersion":"1", "commit":"a".repeat(40), "binarySha256":"b".repeat(64)},
            "network": target.network.to_string(), "genesis": target.genesis, "params": target.params.to_string(),
            "schedule": "fixture", "profile": target.roots.policy, "predecessor": h(17),
            "pages": [{"rows": 1, "bytes": 10, "sha256": "c".repeat(64)}],
            "roots": {
                "block": h(20), "timestampMs": 17, "daa": 6, "blue": 5, "pruningPoint": target.block,
                "pruningUtxo": target.roots.utxo, "pruningInner": paid, "inner": h(21), "palw": h(22),
                "utxo": h(23), "evm": Hash64::default(), "effectiveOrder": h(24),
                "certifiedIndex": target.roots.authorization_index, "secureHead": h(19), "confirmedHead": target.block,
                "pendingLiabilities": h(25), "retainedMaterial": h(26), "sourceReferences": 5, "requiredSourcePairs": 3
            }
        })
    }

    #[test]
    fn archived_payment_replay_rechecks_the_installed_schedule_and_predecessor_even_on_a_pinned_file() {
        use crate::model::stores::gc2_bootstrap::recovery::check_review_candidate;
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let target = local(d.path()).manifest;
        let path = d.path().canonicalize().unwrap().join("retired-generation");
        let h = Hash64::from_u64_word;
        let paid = h(15);
        let mut raw = generation_fixture(target, paid);
        let reopen = |v: &serde_json::Value| {
            let bytes = serde_json::to_vec(v).unwrap();
            fs::write(&path, &bytes).unwrap();
            // Each variant passes its own original file hash and roots.
            // Neither proves the node can replay it under these settings.
            let export = check_review_candidate(&path, &sha256_reader(bytes.as_slice()).unwrap(), &target, paid).unwrap();
            check_export_settings(&export, "fixture", h(17), 4)
        };
        reopen(&raw).unwrap();
        raw["schedule"] = "other".into();
        assert_eq!(reopen(&raw).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        raw["schedule"] = "fixture".into();
        raw["predecessor"] = serde_json::json!(h(18));
        assert_eq!(reopen(&raw).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        raw["predecessor"] = serde_json::json!(h(17));
        raw["roots"]["blue"] = 4.into();
        assert_eq!(reopen(&raw).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        raw["roots"]["blue"] = 5.into();
        reopen(&raw).unwrap();
    }

    #[test]
    fn pinned_review_requires_a_complete_generation_and_preserves_the_export_material_counts() {
        use crate::model::stores::gc2_bootstrap::recovery::check_review_candidate;
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let target = local(d.path()).manifest;
        let path = d.path().canonicalize().unwrap().join("generation");
        let h = Hash64::from_u64_word;
        let paid = h(15);
        let mut raw = generation_fixture(target, paid);
        let inspect = |v: &serde_json::Value| {
            let input = serde_json::to_vec(v).unwrap();
            fs::write(&path, &input).unwrap();
            check_review_candidate(&path, &sha256_reader(input.as_slice()).unwrap(), &target, paid)
        };
        let expected = Gc2ReviewedMaterialsV3 { root: h(26), source_references: 5, required_source_pairs: 3 };
        assert_eq!(inspect(&raw).unwrap().materials, expected);
        raw["dbVersion"] = 11.into();
        raw["maxLinkVersion"] = 3.into();
        raw["multisetDeltas"] = true.into();
        raw["packedBodies"] = true.into();
        assert_eq!(inspect(&raw).unwrap().materials, expected);
        for field in ["inner", "palw", "utxo", "pendingLiabilities", "retainedMaterial"] {
            let mut changed = raw.clone();
            changed["roots"][field] = serde_json::json!(Hash64::default());
            assert!(inspect(&changed).is_err());
        }
        let mut changed = raw.clone();
        changed["roots"]["requiredSourcePairs"] = 6.into();
        assert!(inspect(&changed).is_err());
        for pages in [
            serde_json::json!([]),
            serde_json::json!([{"rows": 2, "bytes": 10, "sha256": "c".repeat(64)}]),
            serde_json::json!([{"rows": 1, "bytes": 10, "sha256": "invalid"}]),
        ] {
            raw["pages"] = pages;
            assert!(inspect(&raw).is_err());
        }
    }

    #[test]
    fn export_review_never_infers_retention_counts_from_a_root_only_reader() {
        let h = Hash64::from_u64_word;
        let expected = Gc2ReviewedMaterialsV3 { root: h(1), source_references: 3, required_source_pairs: 1 };
        let export = Materials::Export(expected);
        export.check(|| panic!(), || Ok(expected)).unwrap();
        assert!(export.check(|| Ok(expected.root), || Err(io::ErrorKind::Unsupported.into())).is_err());
        for observed in [
            Gc2ReviewedMaterialsV3 { root: h(2), ..expected },
            Gc2ReviewedMaterialsV3 { source_references: 4, ..expected },
            Gc2ReviewedMaterialsV3 { required_source_pairs: 0, ..expected },
        ] {
            assert!(export.check(|| panic!(), || Ok(observed)).is_err());
        }
        let empty = Gc2ReviewedMaterialsV3 { source_references: 0, required_source_pairs: 0, ..expected };
        Materials::Export(empty).check(|| panic!(), || Ok(empty)).unwrap();
        Materials::Protected(expected.root).check(|| Ok(expected.root), || panic!()).unwrap();
    }

    #[test]
    fn selected_review_rejects_same_tip_after_import_or_republication() {
        let h = Hash64::from_u64_word;
        let a = Publication { tip: h(1), generation: 2, import_epoch: 3 };
        confirm_publication(a, a).unwrap();
        for b in [Publication { tip: h(4), ..a }, Publication { generation: 5, ..a }, Publication { import_epoch: 6, ..a }] {
            assert_eq!(confirm_publication(a, b).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    pub(super) fn approval_fixture(old: Release) -> Approved<'static> {
        let h = Hash64::from_u64_word;
        let corrected = Release { digest: h(110), ..old };
        Approved {
            old,
            corrected,
            local_handoff: false,
            decoder: None,
            record: Original { sha256: "cause-a", bytes: 1 },
            generation_sha256: "inventory-a",
            original_end_ms: 12345,
            paid_reference: h(111),
            profile: h(112),
            anchor: h(113),
            state: h(114),
            certified: h(115),
            liabilities: h(116),
            paid: h(117),
            causes: &[],
        }
    }

    #[test]
    fn a_cold_recovery_record_cannot_be_reassigned_to_another_genesis_or_extend_the_same_export() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let h = Hash64::from_u64_word;
        let one = approval_fixture(local(temp.path()).release);
        let other = Approved {
            old: Release { genesis: h(121), digest: h(122), ..one.old },
            corrected: Release { genesis: h(121), digest: h(123), ..one.corrected },
            generation_sha256: "different-generation",
            ..one
        };
        let separate = Original { sha256: "second-record", bytes: 2 };
        let unrelated = Approved { record: separate, ..other };
        for (installed, updated) in [(one.old, false), (one.corrected, true)] {
            assert!(lookup(&[one, unrelated], installed, one.record.sha256, updated).is_ok());
            assert!(lookup(&[one, unrelated], installed, separate.sha256, updated).is_err());
            for rows in [[one, other], [other, one]] {
                assert!(lookup(&rows, installed, one.record.sha256, updated).is_err());
            }
            let allowed = Approved { record: separate, local_handoff: true, ..one };
            assert!(lookup(&[one, allowed], installed, separate.sha256, updated).unwrap().local_handoff);
            let changed = Approved { original_end_ms: one.original_end_ms + 1, ..allowed };
            for rows in [[one, changed], [changed, one]] {
                for requested in [one.record.sha256, separate.sha256] {
                    assert!(lookup(&rows, installed, requested, updated).is_err());
                }
            }
        }
    }

    #[test]
    fn both_recovery_readers_reject_competing_paid_pins_before_the_second_opening_arrives() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let old = local(temp.path()).release;
        let h = Hash64::from_u64_word;
        let one = approval_fixture(old);
        let corrected = one.corrected;
        let two = Approved { record: Original { sha256: "cause-b", bytes: 2 }, local_handoff: true, ..one };
        let later = Approved { generation_sha256: "inventory-b", paid: h(118), ..two };
        for sibling in [two, later] {
            for rows in [[one, sibling], [sibling, one]] {
                for (installed, updated) in [(old, false), (corrected, true)] {
                    let pinned = lookup(&rows, installed, one.record.sha256, updated).unwrap();
                    assert!(!pinned.local_handoff);
                    assert_eq!(pinned.paid, one.paid);
                    assert_eq!(lookup(&rows, installed, sibling.record.sha256, updated).unwrap().paid, sibling.paid);
                }
            }
        }
        for conflict in [
            Approved { paid: h(120), ..two },
            Approved { paid_reference: h(120), ..later },
            Approved { profile: h(120), ..later },
            Approved { anchor: h(120), ..later },
            Approved { state: h(120), ..later },
            Approved { certified: h(120), ..later },
            Approved { liabilities: h(120), ..later },
        ] {
            for rows in [[one, conflict], [conflict, one]] {
                for record in [one.record.sha256, conflict.record.sha256] {
                    assert!(lookup(&rows, old, record, false).is_err());
                    assert!(lookup(&rows, corrected, record, true).is_err());
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_online_stopped_reader_opens_only_the_approved_notice_before_the_paid_export_arrives() {
        use sha2::{Digest, Sha256};
        let temporary = kaspa_database::utils::get_kaspa_tempdir();
        let base = temporary.path().canonicalize().unwrap();
        let evidence = base.join("evidence");
        fs::create_dir(&evidence).unwrap();
        let mut guard = local(&evidence);
        guard.seal(true).unwrap();
        guard.publish_companion().unwrap();
        let h = Hash64::from_u64_word;
        let (id, branch) = (h(30), h(31));
        let name = format!("notice-{id}");
        let target = ManifestV1 { generation: 2, previous: guard.operator, verifier: 2, ..guard.manifest };
        let notice = borsh::to_vec(&(
            guard.manifest,
            id,
            branch,
            None::<(Hash64, u32, u32)>,
            guard.manifest.roots.liabilities,
            h(32),
            b"G2FAULT3-original".as_slice(),
        ))
        .unwrap();
        let original = base.join(&name);
        fs::write(&original, &notice).unwrap();
        let digest = sha256_reader(notice.as_slice()).unwrap();
        let causes = [Cause { name: &name, original: Original { sha256: &digest, bytes: notice.len() as u64 } }];
        let facts = record::Facts {
            old: guard.operator,
            corrected: target.digest().unwrap(),
            verifier: target.verifier,
            profile: target.roots.policy,
            anchor: target.block,
            state: target.roots.state,
            certified: target.roots.authorization_index,
            liabilities: target.roots.liabilities,
            paid: h(33),
            causes: vec![name.clone()],
        };
        let raw = borsh::to_vec(&facts).unwrap();
        let hash = sha256_reader(raw.as_slice()).unwrap();
        let rows = [Approved {
            corrected: Release { digest: facts.corrected, verifier: facts.verifier, ..guard.release },
            decoder: Some(record::fixture),
            record: Original { sha256: &hash, bytes: raw.len() as u64 },
            profile: facts.profile,
            anchor: facts.anchor,
            state: facts.state,
            certified: facts.certified,
            liabilities: facts.liabilities,
            paid: facts.paid,
            causes: &causes,
            ..approval_fixture(guard.release)
        }];
        guard.source = base.join("origin");
        let input = Request {
            network: guard.manifest.network.to_string(),
            record: base.join("record"),
            sha256: hash.clone(),
            manifest: guard.source.clone(),
            generation: base.join("absent"),
            generation_sha256: rows[0].generation_sha256.to_owned(),
            paid: facts.paid,
            operator_digest: facts.corrected,
            adopt: None,
        };
        fs::write(&guard.source, borsh::to_vec(&target).unwrap()).unwrap();
        fs::write(&input.record, &raw).unwrap();
        guard.review = Some(input.clone());
        assert!(guard.notice_pin_from(id, &rows).is_err());
        guard.mark_stopped().unwrap();
        assert!(guard.notice_pin_from(id, &[]).is_err());
        assert!(guard.notice_pin_from(h(35), &rows).is_err());
        let pin = guard.notice_pin_from(id, &rows).unwrap();
        assert_eq!(pin, (digest.as_str(), notice.len() as u64));
        assert!(guard.pinned_notice_branch(id, &original, pin).is_err());
        let intent = evidence.join(format!("pending-v1-{name}"));
        fs::write(&intent, Sha256::new().chain_update(name.as_bytes()).chain_update([0]).chain_update(&notice).finalize()).unwrap();
        assert_eq!(guard.pinned_notice_branch(id, &original, pin).unwrap(), branch);
        fs::write(&input.record, b"replaced").unwrap();
        assert!(guard.notice_pin_from(id, &rows).is_err());
        assert!(guard.permit().is_err() && intent.exists() && !evidence.join(name).exists() && !input.generation.exists());
    }

    #[test]
    fn original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let external = kaspa_database::utils::get_kaspa_tempdir();
        let mut q = local(d.path());
        q.seal(true).unwrap();
        let bytes = borsh::to_vec(&q.manifest).unwrap();
        q.stop("lost-custody-v1", &bytes).unwrap();
        let subject = Hash64::from_u64_word(98);
        let name = format!("notice-{subject}");
        let notice = borsh::to_vec(&(
            q.manifest,
            subject,
            Hash64::from_u64_word(22),
            Some((q.manifest.block, 0u32, 1u32)),
            q.manifest.roots.liabilities,
            Hash64::from_u64_word(23),
            b"sealed fixture".as_slice(),
        ))
        .unwrap();
        q.stop(&name, &notice).unwrap();
        let next = ManifestV1 { generation: 2, previous: q.operator, verifier: q.manifest.verifier + 1, ..q.manifest };
        let pin = next.digest().unwrap();
        let approved = Release { digest: pin, verifier: next.verifier, ..q.release };
        let manifest = external.path().join("new");
        let record = external.path().join("record");
        fs::write(&manifest, borsh::to_vec(&next).unwrap()).unwrap();
        let paid = Hash64::from_u64_word(44);
        let facts = record::Facts {
            old: q.release.digest,
            corrected: pin,
            verifier: next.verifier,
            profile: next.roots.policy,
            anchor: next.block,
            state: next.roots.state,
            certified: next.roots.authorization_index,
            liabilities: next.roots.liabilities,
            paid,
            causes: vec![name.clone(), "lost-custody-v1".to_string()],
        };
        let ledger = borsh::to_vec(&facts).unwrap();
        fs::write(&record, &ledger).unwrap();
        let source_hash = sha256_reader(ledger.as_slice()).unwrap();
        let notice_hash = sha256_reader(notice.as_slice()).unwrap();
        let stop_hash = sha256_reader(bytes.as_slice()).unwrap();
        let causes = [
            Cause { name: &name, original: Original { sha256: &notice_hash, bytes: notice.len() as u64 } },
            Cause { name: "lost-custody-v1", original: Original { sha256: &stop_hash, bytes: bytes.len() as u64 } },
        ];
        let approved = Approved {
            old: q.release,
            local_handoff: false,
            decoder: Some(record::fixture),
            record: Original { sha256: &source_hash, bytes: ledger.len() as u64 },
            corrected: approved,
            generation_sha256: "fixture",
            original_end_ms: next.expires_ms,
            paid_reference: Hash64::from_u64_word(45),
            profile: next.roots.policy,
            anchor: next.block,
            state: next.roots.state,
            certified: next.roots.authorization_index,
            liabilities: next.roots.liabilities,
            paid,
            causes: &causes,
        };
        let mut input = Request {
            adopt: None,
            network: q.manifest.network.to_string(),
            record,
            sha256: source_hash.clone(),
            manifest,
            operator_digest: pin,
            paid,
            generation: external.path().join("absent"),
            generation_sha256: "fixture".to_owned(),
        };
        approved.check_request(&input).unwrap();
        for other in [
            Request { network: "wrong".into(), ..input.clone() },
            Request { operator_digest: q.operator, ..input.clone() },
            Request { sha256: "another".into(), ..input.clone() },
            Request { generation_sha256: "other".into(), ..input.clone() },
            Request { paid: Hash64::default(), ..input.clone() },
        ] {
            assert!(approved.check_request(&other).is_err());
        }
        q.source = input.manifest.clone();
        let versions = [approved];
        assert!(lookup(&versions, q.release, &source_hash, false).is_ok());
        assert!(lookup(&versions, approved.corrected, &source_hash, true).is_ok());
        assert!(lookup(&versions, q.release, &source_hash, true).is_err());
        let another = Release { digest: Hash64::from_u64_word(100), ..approved.corrected };
        let fork = [approved, Approved { corrected: another, ..approved }];
        assert!(lookup(&fork, approved.corrected, &source_hash, true).is_err());
        let alternate = [approved, Approved { old: another, ..approved }];
        assert!(lookup(&alternate, q.release, &source_hash, false).is_err());
        // Selecting the exact record cannot mask a different approved
        // record that forks either endpoint, regardless of inventory order.
        let separate = Approved { record: Original { sha256: "another record", ..approved.record }, ..approved };
        let next_release = Release { digest: Hash64::from_u64_word(101), ..approved.corrected };
        let adjacent = Approved { old: approved.corrected, corrected: next_release, ..separate };
        for other in [
            Approved { corrected: another, ..separate },
            Approved { old: another, ..separate },
            Approved { old: approved.corrected, corrected: approved.old, ..separate },
            Approved { old: Release { verifier: q.release.verifier, ..approved.corrected }, ..adjacent },
        ] {
            for rows in [[approved, other], [other, approved]] {
                assert!(lookup(&rows, q.release, &source_hash, false).is_err());
                assert!(lookup(&rows, approved.corrected, &source_hash, true).is_err());
            }
        }
        for other in [separate, adjacent, Approved { old: another, corrected: q.release, ..separate }] {
            for rows in [[approved, other], [other, approved]] {
                assert!(lookup(&rows, q.release, &source_hash, false).is_ok());
                assert!(lookup(&rows, approved.corrected, &source_hash, true).is_ok());
            }
        }
        let wrong_network = [Approved { corrected: Release { genesis: Hash64::from_u64_word(111), ..another }, ..approved }];
        assert!(lookup(&wrong_network, q.release, &source_hash, false).is_err());
        let predecessor = |pin| approved.predecessor(&q.evidence, &input.manifest, pin, &input);
        assert!(predecessor(pin).is_err());
        let owner = q.evidence.join(companion::OWNER);
        fs::write(&owner, &bytes).unwrap();
        assert_eq!(predecessor(pin).unwrap(), q.manifest);
        // Even before the paid export is mounted, the corrected reader
        // must reject a second path aliasing the same distribution.
        let distinct = external.path().join("distribution");
        fs::hard_link(&input.manifest, &distinct).unwrap();
        assert!(approved.predecessor(&q.evidence, &distinct, pin, &input).is_err());
        fs::remove_file(&distinct).unwrap();
        fs::copy(&input.manifest, &distinct).unwrap();
        assert_eq!(approved.predecessor(&q.evidence, &distinct, pin, &input).unwrap(), q.manifest);
        assert!(predecessor(q.operator).is_err());
        fs::write(&owner, borsh::to_vec(&next).unwrap()).unwrap();
        assert!(predecessor(pin).is_err());
        fs::write(&owner, &bytes).unwrap();
        assert_eq!(approved.match_originals(&q, &input).unwrap(), next);
        for unfinished in ["pending-v1-another", "staging-v1-another"] {
            let path = q.evidence.join(unfinished);
            fs::write(&path, []).unwrap();
            assert_eq!(approved.match_originals(&q, &input).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(*q.review_progress.lock().unwrap(), Progress::IncompleteOriginal);
            fs::remove_file(path).unwrap();
        }
        let stale = Release { verifier: q.release.verifier, ..approved.corrected };
        assert!(Approved { corrected: stale, ..approved }.match_originals(&q, &input).is_err());
        assert!(approved.check(&q, &input).is_err());
        assert!(sources::Sources::capture(&q, &input, &approved).is_err());
        fs::hard_link(&input.record, &input.generation).unwrap();
        assert!(sources::Sources::capture(&q, &input, &approved).is_err());
        fs::remove_file(&input.generation).unwrap();
        fs::write(&input.generation, b"generation").unwrap();
        let pending = q.evidence.join(format!("pending-v1-{name}"));
        let notice_path = q.evidence.join(&name);
        let staged = q.evidence.join(format!("staging-v1-{name}"));
        fs::rename(&notice_path, &staged).unwrap();
        fs::write(&pending, [0; 32]).unwrap();
        q.reviewing(Progress::PhysicalInputs);
        assert_eq!(sources::Sources::capture(&q, &input, &approved).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*q.review_progress.lock().unwrap(), Progress::IncompleteOriginal);
        fs::rename(&staged, &notice_path).unwrap();
        fs::remove_file(&pending).unwrap();
        let extra = q.evidence.join("conflicting-generation");
        fs::write(&extra, &bytes).unwrap();
        // Capture with the extra name already present, so timestamp and
        // inode comparisons alone would succeed on the very next check.
        let after_arrival = sources::Sources::capture(&q, &input, &approved).unwrap();
        assert!(after_arrival.confirm(&q, &input, &approved).is_err());
        assert_eq!(*q.review_progress.lock().unwrap(), Progress::Originals);
        fs::remove_file(extra).unwrap();
        let original_files = sources::Sources::capture(&q, &input, &approved).unwrap();
        original_files.confirm(&q, &input, &approved).unwrap();
        fs::rename(&input.generation, external.path().join("old-export")).unwrap();
        fs::write(&input.generation, b"generation").unwrap();
        assert!(original_files.confirm(&q, &input, &approved).is_err());
        let stable = sources::Sources::capture(&q, &input, &approved).unwrap();
        stable.confirm(&q, &input, &approved).unwrap();
        q.custody_loss.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(stable.confirm_directory(&q, &approved).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(*q.review_progress.lock().unwrap(), Progress::IncompleteOriginal);
        q.custody_loss.store(false, std::sync::atomic::Ordering::Release);
        fs::remove_file(&owner).unwrap();
        assert!(approved.match_originals(&q, &input).is_err());
        fs::write(&owner, &bytes).unwrap();
        assert!(stable.confirm(&q, &input, &approved).is_err());
        input.paid = Hash64::default();
        assert!(approved.match_originals(&q, &input).is_err());
        input.paid = paid;
        input.operator_digest = q.operator;
        assert!(approved.match_originals(&q, &input).is_err());
        input.operator_digest = pin;
        input.sha256 = stop_hash.clone();
        assert!(approved.match_originals(&q, &input).is_err());
        input.sha256 = source_hash.clone();
        q.stop("conflicting-generation", &bytes).unwrap();
        assert!(approved.match_originals(&q, &input).is_err());
        assert!(q.permit().is_err());
    }
}
