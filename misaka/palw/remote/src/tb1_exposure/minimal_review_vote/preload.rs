//! One speculative, local-only artifact for a pre-EXEC G14 candidate.
//! A cache hit saves authentication I/O. It grants no allocation or verdict.
//! The selected replay still checks the actual decoder frame, meter, history,
//! roots and Ticket; an absent or stale artifact takes the ordinary cold path.
use super::{MinimalReviewSettingsV2, invalid, optional_file, read_replay_state, worker_configuration_id};
use crate::registered_artifact::LocalSelection;
use crate::tb1_exposure::{replay_slots, resident_authority::legacy::WorkerPolicyTermsV1};
use kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_fast_final600::PREPARED_CYCLES_AHEAD,
    palw_fast_worker_v1::minimal_review::ReplayWorkV1,
    palw_minimal_review_v1::ReviewRoleV1,
    palw_state_v2::{PalwChainStateV2, fast_jobs::JobPhaseV1},
};
use misaka_palw_tir_exec::node::{TirArtifactV1, TirResidencyPolicyV1, qf1::RunControl};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::tb1_exposure) struct Binding {
    config: Hash64,
    epoch: u64,
    network: Hash64,
    class: Hash64,
    inventory: Hash64,
    descriptor: Hash64,
    rule: Hash64,
    decoder: Hash64,
    runtime: Hash64,
}

impl Binding {
    pub(in crate::tb1_exposure) fn same_artifact(&self, other: &Self) -> bool {
        self.class == other.class && self.inventory == other.inventory
    }

    pub(in crate::tb1_exposure) fn keep_ahead_of(&self, completed: &Self) -> bool {
        self.network == completed.network
            && self.config == completed.config
            && (self.epoch > completed.epoch || (self.epoch == completed.epoch && !self.same_artifact(completed)))
    }

    fn eligible(&self, selected: &Self, role: ReviewRoleV1) -> bool {
        role == ReviewRoleV1::G14 && self == selected
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::tb1_exposure) struct Stamp {
    acquisition: Option<Hash64>,
    device: u64,
    inode: u64,
    size: u64,
    changed: (i64, i64),
    modified: (i64, i64),
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::symlink_metadata(path).ok()?;
    (m.is_file() && m.len() > 0).then_some(Stamp {
        acquisition: None,
        device: m.dev(),
        inode: m.ino(),
        size: m.len(),
        changed: (m.ctime(), m.ctime_nsec()),
        modified: (m.mtime(), m.mtime_nsec()),
    })
}

pub(in crate::tb1_exposure) struct Prepared {
    pub(in crate::tb1_exposure) binding: Binding,
    pub(in crate::tb1_exposure) stamp: Stamp,
    artifact: TirArtifactV1,
}

impl Prepared {
    pub(in crate::tb1_exposure) fn load(binding: Binding, path: PathBuf, before: Stamp, control: &RunControl) -> Option<Self> {
        let file = Stamp { acquisition: None, ..before };
        if stamp(&path)? != file {
            return None;
        }
        let artifact = TirArtifactV1::open_authenticated_with_control(&path, TirResidencyPolicyV1::PageCache, control).ok()?;
        if stamp(&path)? != file
            || artifact.container().path != path
            || artifact.inventory_root().ok()?.0 != binding.inventory
            || artifact.class().ok()?.class_id(&binding.inventory) != binding.class
        {
            return None;
        }
        artifact.check_weights_unmodified().ok()?;
        control.check().ok()?;
        Some(Self { binding, stamp: before, artifact })
    }
}

impl Binding {
    fn location(&self, lookup: &LocalSelection) -> Option<(PathBuf, Stamp)> {
        let (path, acquisition) = lookup.resolve(self.network, self.class, self.inventory)?;
        let file = Stamp { acquisition, ..stamp(&path)? };
        Some((path, file))
    }

    fn selected(work: &ReplayWorkV1, config: Hash64, epoch: u64) -> Self {
        let c = &work.context;
        Self {
            config,
            epoch,
            network: c.network_id,
            class: work.history.decoder.class_id,
            inventory: c.model_artifact,
            descriptor: c.model_descriptor,
            rule: c.rule,
            decoder: c.decoder,
            runtime: c.runtime_semantics,
        }
    }
}

// A warm artifact is held by one numerical worker at a time. The only
// reusable value is the unchanged mapping, never a previous claim's facts.
pub(super) fn execute(
    path: &Path,
    work: &ReplayWorkV1,
    config: Hash64,
    epoch: u64,
    resident: bool,
    permit: &replay_slots::Permit,
    delivery: Option<&crate::delivery::DeliveryRun>,
) -> io::Result<Option<CanonicalExecutionFactsV1>> {
    let binding = Binding::selected(work, config, epoch);
    let local = if resident && work.role == ReviewRoleV1::G14 {
        LocalSelection::read(path).and_then(|lookup| binding.location(&lookup))
    } else {
        None
    };
    let prepared = permit.prepared(local.as_ref().map(|(_, file)| (binding, *file)));
    let mut artifact = prepared
        .filter(|entry| entry.binding.eligible(&binding, work.role) && entry.artifact.check_weights_unmodified().is_ok())
        .map(|entry| entry.artifact);
    let result = super::replay_selected_minimal_facts(path, work, &mut artifact, delivery)?;
    if let Some(artifact) = artifact {
        artifact.check_weights_unmodified().map_err(io::Error::other)?;
        if let Some(before) = local {
            if LocalSelection::read(path).and_then(|lookup| binding.location(&lookup)).as_ref() != Some(&before) {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "review model changed during numerical replay"));
            }
            if artifact.container().path == before.0 {
                replay_slots::retain_prepared(Box::new(Prepared { binding, stamp: before.1, artifact }));
            }
        }
    }
    Ok(result)
}

fn candidates(
    state: &PalwChainStateV2,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    policy: &WorkerPolicyTermsV1,
    cfg: &MinimalReviewSettingsV2,
    queue: &mut Vec<(Binding, Hash64)>,
) -> io::Result<()> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    if point.block != tip
        || !(policy.not_before_daa..policy.expires_daa).contains(&point.daa_score)
        || !params.resident_service_v3_active_at(point.daa_score)
    {
        return Ok(());
    }
    let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(()) };
    let elapsed = state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
    let now = profile.origin_ms.checked_add(elapsed).ok_or_else(|| invalid("preload clock overflow"))?;
    let current = profile
        .cycle_at(kaspa_consensus_core::palw_fast_final600::ConsensusTimeMs(now))
        .ok_or_else(|| invalid("preload before profile origin"))?;
    let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(|_| invalid("preload exceeds native slot width"))?;
    for offset in 1..=PREPARED_CYCLES_AHEAD {
        let sequence = current.checked_add(offset).ok_or_else(|| invalid("preload sequence overflow"))?;
        // The index is sorted by offer id and bounded across all leases.
        // Multiple occupants must not disable preparation for this operator.
        let occupants = state.fast_cycle_profile_occupancy(&profile, sequence, limit)?;
        for (id, lease) in &occupants {
            let Some(duty) = state.fast_cycle_lease(*lease)? else { continue };
            if duty.closed() || !duty.lease.resident() {
                continue;
            }
            let Some(row) = state.fast_cycle_offer(*id)? else { continue };
            let offer = &row.offer;
            let Some(terms) = &offer.review else { continue };
            if offer.version != 2
                || offer.profile != cfg.profile
                || offer.network != policy.network
                || !matches!(row.phase, JobPhaseV1::Queued)
                || terms.original_deadline_ms <= now
                || !duty.review_window_possible(offer, point.daa_score)?
            {
                continue;
            }
            let Some(set) = state.minimal_review_candidate_snapshot(terms.candidate_snapshot)? else { continue };
            let job = &offer.job;
            if set.lease != *lease
                || set.profile != cfg.profile
                || set.network != policy.network
                || set.job_scope != job.id()
                || set.model != job.class_id
                || set.execution_contract != job.gc2.rule
                || set.miner_operator == cfg.operator
                || !set.candidates.iter().any(|c| {
                    c.operator_id == cfg.operator
                        && c.model == job.class_id
                        && c.execution_contract == job.gc2.rule
                        && c.role_mask & (1 << ReviewRoleV1::G14.index()) != 0
                        && c.control_group != set.miner_control_group
                        && kaspa_hashes::blake2b_512_address_payload(&c.signing_key) == policy.worker
                })
            {
                continue;
            }
            let candidate = (
                Binding {
                    config: policy.worker_configuration,
                    epoch,
                    network: offer.network,
                    class: job.class_id,
                    inventory: job.model_root,
                    descriptor: job.gc2.model_descriptor,
                    rule: job.gc2.rule,
                    decoder: job.gc2.decoder,
                    runtime: job.gc2.runtime_semantics,
                },
                *id,
            );
            queue.push(candidate);
        }
    }
    Ok(())
}

/// Called only by the normal gateway with its checked finite policy. No
/// worker seed, signing callback, replay input or fetch hook is accessed.
pub fn poll(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    root: &Path,
    policy: &WorkerPolicyTermsV1,
) -> io::Result<()> {
    if params.palw_resident_service_v3.is_none() || policy.version != 2 {
        return Ok(());
    }
    policy.check(params)?;
    let Some(raw) = optional_file(&root.join("minimal-review-worker.json"), 8192)? else { return Ok(()) };
    if worker_configuration_id(&raw) != policy.worker_configuration {
        return Ok(());
    }
    let cfg: MinimalReviewSettingsV2 = serde_json::from_slice(&raw)?;
    if cfg.version != 3
        || cfg.operator == Hash64::default()
        || cfg.genesis != params.genesis.hash
        || Some(cfg.profile) != policy.fast_final_profile
    {
        return Ok(());
    }
    let path = root.join(&cfg.model);
    let mut queue = Vec::new();
    let mut called = false;
    read_replay_state(native, tip, epoch, &mut |state| {
        if called {
            return Err(invalid("preload source repeated its selected-state callback"));
        }
        called = true;
        candidates(state, params, tip, epoch, policy, &cfg, &mut queue)
    })?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    // Resolve passive file locations only after releasing the selected view.
    // No fallback to another operator's model or automatic acquisition.
    if queue.is_empty() {
        return Ok(());
    }
    let Some(lookup) = LocalSelection::read(&path) else { return Ok(()) };
    select(queue, &lookup, replay_slots::preload)
}

fn select(
    queue: Vec<(Binding, Hash64)>,
    lookup: &LocalSelection,
    mut enqueue: impl FnMut(Binding, PathBuf, Stamp, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    for (binding, offer) in queue {
        let Some((source, file)) = binding.location(lookup) else { continue };
        if enqueue(binding, source, file, offer)? {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn binding() -> Binding {
        let h = Hash64::from_u64_word;
        Binding {
            config: h(1),
            epoch: 2,
            network: h(3),
            class: h(4),
            inventory: h(5),
            descriptor: h(6),
            rule: h(7),
            decoder: h(8),
            runtime: h(9),
        }
    }

    #[test]
    fn queued_models_advance_only_past_unusable_candidates_and_stop_on_a_busy_slot() {
        let h = Hash64::from_u64_word;
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("registered");
        fs::write(&model, b"candidate").unwrap();
        let lookup = LocalSelection::read(&model).unwrap();
        let saved = binding();
        let other = Binding { class: h(11), inventory: h(12), ..saved };
        let queue = vec![(saved, h(13)), (other, h(14)), (saved, h(15))];
        let mut offers = Vec::new();
        select(queue, &lookup, |_, _, _, id| {
            offers.push(id);
            Ok(id == h(14))
        })
        .unwrap();
        assert_eq!(offers, [h(13), h(14)]);
        assert!(saved.keep_ahead_of(&other));
        assert!(!saved.keep_ahead_of(&Binding { epoch: saved.epoch + 1, ..other }));
        assert!(saved.keep_ahead_of(&Binding { epoch: saved.epoch - 1, ..saved }));
    }

    #[test]
    fn prepared_inventory_never_substitutes_a_different_execution_or_authority() {
        let saved = binding();
        let h = Hash64::from_u64_word;
        assert!(saved.eligible(&saved, ReviewRoleV1::G14));
        assert!(saved.same_artifact(&Binding { epoch: 3, ..saved }));
        assert!(!saved.same_artifact(&Binding { class: h(10), ..saved }));
        assert!(!saved.same_artifact(&Binding { inventory: h(10), ..saved }));
        assert!(!saved.eligible(&saved, ReviewRoleV1::GateC));
        for changed in [
            Binding { config: h(10), ..saved },
            Binding { epoch: 3, ..saved },
            Binding { network: h(10), ..saved },
            Binding { class: h(10), ..saved },
            Binding { inventory: h(10), ..saved },
            Binding { descriptor: h(10), ..saved },
            Binding { rule: h(10), ..saved },
            Binding { decoder: h(10), ..saved },
            Binding { runtime: h(10), ..saved },
        ] {
            assert!(!saved.eligible(&changed, ReviewRoleV1::G14));
        }
    }

    #[test]
    fn replacement_at_the_same_path_invalidates_identical_size() {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("registered");
        let replacement = temp.path().join("replacement");
        fs::write(&model, b"original").unwrap();
        let old = stamp(&model).unwrap();
        assert!(old != Stamp { acquisition: Some(Hash64::from_u64_word(1)), ..old });
        fs::write(&replacement, b"replaced").unwrap();
        fs::rename(&replacement, &model).unwrap();
        assert!(stamp(&model).is_some_and(|actual| actual != old));
        fs::remove_file(&model).unwrap();
        assert!(stamp(&model).is_none());
    }
}
