//! Bounded resident archive work. The explicit managed roots are local
//! deletion authority; the own native release is the separate consensus gate.
use super::successor_exchange::{funding::bounded_packet, retain_once};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::params::Params, palw_user_views_v1::PalwCourtTargetV1};
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::managed_archive::{Archive, ArchivePaths};
#[cfg(test)]
use misaka_palw_remote::tb1_exposure::resident_authority::legacy::ManagedArchivePairV1 as Pair;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use misaka_palw_remote::tb1_exposure::resident_authority::legacy::ManagedArchivePlanV1 as Plan;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedClaim {
    claim: Hash64,
    pair: usize,
}

pub(super) struct Controller {
    root: PathBuf,
    plan: Plan,
    id: Hash64,
    claims: BTreeMap<Hash64, usize>,
    pending_claims: BTreeMap<Hash64, usize>,
    after: Option<Hash64>,
    last_poll: Option<Instant>,
    last_warning: Option<Instant>,
    admission_capacity: bool,
}
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn claim_name(name: &str) -> Option<Hash64> {
    let raw = name
        .strip_prefix("original-")
        .and_then(|s| s.strip_suffix(".tiles").or_else(|| s.strip_suffix(".jsonl")))
        .or_else(|| name.strip_prefix("panel-").and_then(|s| s.strip_suffix(".jsonl")))?;
    let claim: Hash64 = raw.parse().ok()?;
    (claim != Hash64::default() && claim.to_string() == raw).then_some(claim)
}
impl Controller {
    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<Plan>> {
        let Some(raw) = bounded_packet(&root.join("managed-court-archives-v1.json"), 32 << 10)? else { return Ok(None) };
        let mut plan: Plan = serde_json::from_slice(&raw)?;
        if plan.version != 1
            || plan.genesis != params.genesis.hash
            || plan.maximum_total_claims == 0
            || plan.maximum_total_claims > 4096
            || plan.maximum_live_claims == 0
            || plan.maximum_live_claims > 128
            || plan.maximum_live_claims > plan.maximum_total_claims
            || plan.maximum_payload_bytes_per_claim == 0
            || plan.pairs.is_empty()
            || plan.pairs.len() > 8
        {
            return Err(invalid("invalid finite managed Court archive authority"));
        }
        let mut paths = BTreeSet::new();
        for pair in &mut plan.pairs {
            pair.directory = root.join(&pair.directory).canonicalize()?;
            pair.backup = root.join(&pair.backup).canonicalize()?;
            for path in [&pair.directory, &pair.backup] {
                if !path.is_dir() || !paths.insert(path.clone()) {
                    return Err(invalid("managed archive roots overlap or are not directories"));
                }
            }
        }
        if paths.iter().any(|a| paths.iter().any(|b| a != b && a.starts_with(b))) {
            return Err(invalid("managed archive roots must not be nested"));
        }
        Ok(Some(plan))
    }

    pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let configured = Self::read_settings(root, params)?.is_some();
        Ok(configured)
    }

    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(plan) = Self::read_settings(root, params)? else { return Ok(None) };
        let bytes = serde_json::to_vec(&plan)?;
        let id = Hash64::from_bytes(*blake2b_simd::blake2b(&bytes).as_array());
        retain_once(root, "managed-court-archive-authority-v1", &bytes)?;
        let mut claims = BTreeMap::new();
        let mut pending_claims = BTreeMap::new();
        let mut missing = false;
        for index in 0..plan.maximum_total_claims {
            match bounded_packet(&root.join(format!("managed-gc-claim-{id}-{index}")), 1024)? {
                Some(raw) => {
                    if missing {
                        return Err(invalid("managed archive claim journal has a gap"));
                    }
                    let row: ManagedClaim = serde_json::from_slice(&raw)?;
                    if row.claim == Hash64::default() || row.pair >= plan.pairs.len() || claims.insert(row.claim, row.pair).is_some() {
                        return Err(invalid("invalid or duplicate managed archive claim"));
                    }
                    if bounded_packet(&root.join(format!("managed-gc-done-{}", row.claim)), 32 << 10)?.is_none() {
                        pending_claims.insert(row.claim, row.pair);
                    }
                }
                None => missing = true,
            }
        }
        Ok(Some(Self {
            root: root.into(),
            plan,
            id,
            claims,
            pending_claims,
            after: None,
            last_poll: None,
            last_warning: None,
            admission_capacity: false,
        }))
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi) {
        if self.last_poll.is_some_and(|last| last.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.last_poll = Some(Instant::now());
        if let Err(error) = self.poll_one(native)
            && error.kind() != io::ErrorKind::WouldBlock
            && self.last_warning.is_none_or(|at| at.elapsed() >= Duration::from_secs(30))
        {
            kaspa_core::warn!("[palw-managed-gc] {error}");
            self.last_warning = Some(Instant::now());
        }
    }

    /// Retained Court pins may exceed the normal intake allowance. Collection
    /// continues for independently released claims while new intake stays shut.
    pub(super) fn admission_available(&self) -> bool {
        self.admission_capacity
    }

    /// Called only while the local numerical worker slot is exclusively held.
    /// The cached poll result may predate the last completed archive write.
    pub(super) fn admit_original(&mut self, bytes: u64) -> io::Result<bool> {
        self.admission_capacity = false;
        let (live, exceeded) = self.discover()?;
        self.admission_capacity = self.has_admission_capacity(&live, exceeded);
        Ok(self.admission_capacity && bytes <= self.plan.maximum_payload_bytes_per_claim)
    }

    fn discover(&self) -> io::Result<(BTreeMap<Hash64, (usize, u64)>, bool)> {
        let mut live = BTreeMap::<Hash64, (usize, u64)>::new();
        let mut capacity_exceeded = false;
        let mut examined = 0usize;
        for (pair_index, pair) in self.plan.pairs.iter().enumerate() {
            for entry in std::fs::read_dir(&pair.directory)? {
                examined += 1;
                if examined > 65536 {
                    return Err(invalid("managed archive directory exceeds bounded discovery work"));
                }
                let entry = entry?;
                let Some(claim) = entry.file_name().to_str().and_then(claim_name) else { continue };
                let meta = std::fs::symlink_metadata(entry.path())?;
                if !meta.is_file() {
                    return Err(invalid("managed payload is not a regular file"));
                }
                let value = live.entry(claim).or_insert((pair_index, 0));
                if value.0 != pair_index {
                    return Err(invalid("same claim is present in multiple managed roots"));
                }
                value.1 = value.1.checked_add(meta.len()).ok_or_else(|| invalid("managed archive size overflow"))?;
                if value.1 > self.plan.maximum_payload_bytes_per_claim || live.len() > self.plan.maximum_live_claims as usize {
                    capacity_exceeded = true;
                }
            }
        }
        Ok((live, capacity_exceeded))
    }

    fn has_admission_capacity(&self, live: &BTreeMap<Hash64, (usize, u64)>, capacity_exceeded: bool) -> bool {
        // A live claim that already has a journal row occupies one cumulative slot.
        // An unjournaled live payload also needs an available slot for its eventual GC.
        let unjournaled = live.keys().filter(|claim| !self.claims.contains_key(*claim)).count();
        !capacity_exceeded
            && live.len() < self.plan.maximum_live_claims as usize
            && self.claims.len() + unjournaled < self.plan.maximum_total_claims as usize
    }

    fn poll_one(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        self.admission_capacity = false;
        let (live, capacity_exceeded) = self.discover()?;
        self.admission_capacity = self.has_admission_capacity(&live, capacity_exceeded);
        // The startup journal restores pending claims even if collection already
        // unlinked their payload. Discovery still checks live files on every poll.
        let mut work = self.pending_claims.clone();
        work.extend(live.iter().map(|(claim, (pair, _))| (*claim, *pair)));
        let lane = super::claim_scan::Lane::Archive;
        if self.after.is_none() {
            self.after = lane.resume(&self.root, self.id, native, native.get_sink())?;
        }
        let selected = work
            .range((std::ops::Bound::Excluded(self.after.unwrap_or_default()), std::ops::Bound::Unbounded))
            .next()
            .or_else(|| work.first_key_value())
            .map(|(claim, pair)| (*claim, *pair));
        let Some((claim, pair)) = selected else { return Ok(()) };
        if self.after != Some(claim) {
            self.after = Some(claim);
            lane.save(&self.root, self.id, native.get_sink(), self.after)?;
        }
        let Some((_, Some(json))) = native.palw_court_state_v1(PalwCourtTargetV1::ArchiveRelease { claim })? else { return Ok(()) };
        let value: serde_json::Value = serde_json::from_str(&json)?;
        // No public-window opener, pending timely case/supply obligation or
        // unresolved rollback fence remains an explicit native retention pin.
        let Some(release_id) = release_authority(&value, claim, self.plan.genesis)? else { return Ok(()) };
        if let Some(old) = self.claims.get(&claim) {
            if *old != pair {
                return Err(invalid("managed claim moved outside its admitted archive roots"));
            }
        } else {
            if self.claims.len() >= self.plan.maximum_total_claims as usize {
                return Err(invalid("finite managed claim authority exhausted"));
            }
            retain_once(
                &self.root,
                &format!("managed-gc-claim-{}-{}", self.id, self.claims.len()),
                &serde_json::to_vec(&ManagedClaim { claim, pair })?,
            )?;
            self.claims.insert(claim, pair);
            self.pending_claims.insert(claim, pair);
        }
        let pair = &self.plan.pairs[pair];
        let archive = Archive::open(&ArchivePaths {
            genesis: self.plan.genesis,
            claim,
            directory: pair.directory.clone(),
            backup: pair.backup.clone(),
        })?;
        let saved = format!("managed-gc-saved-{claim}");
        if bounded_packet(&self.root.join(&saved), 256)?.is_none() {
            let digest = archive.save()?;
            retain_once(&self.root, &saved, digest.as_bytes())?;
        }
        let receipt = archive.collect_native_for(native, Some(release_id))?;
        if receipt.claim != claim || receipt.genesis != self.plan.genesis || receipt.release_id != release_id {
            return Err(invalid("native archive release changed during managed collection"));
        }
        if !receipt.physical_gc_done {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "native archive physical recovery remains unconfirmed"));
        }
        // Six hours is the public refutation opportunity. Timely unresolved
        // cases retain their payload beyond it; elapsed wall time never grants
        // deletion authority and is not a failed collection by itself.
        let bytes = serde_json::to_vec(&receipt)?;
        retain_once(&self.root, &format!("managed-gc-done-{claim}"), &bytes)?;
        self.pending_claims.remove(&claim);
        Ok(())
    }
}

fn release_authority(value: &serde_json::Value, claim: Hash64, genesis: Hash64) -> io::Result<Option<Hash64>> {
    if value.get("release").and_then(serde_json::Value::as_bool) != Some(true) {
        return Ok(None);
    }
    // Legacy archive v1 remains on its existing route. The abandoned v2 draft
    // is not accepted by this new public-window-aware resident collector.
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(3) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "managed resident GC requires native release v3"));
    }
    let id = |field: &str| -> io::Result<Hash64> {
        let parsed: Hash64 =
            serde_json::from_value(value.get(field).cloned().ok_or_else(|| invalid("native release identity missing"))?)?;
        if parsed == Hash64::default() {
            return Err(invalid("native release identity is empty"));
        }
        Ok(parsed)
    };
    if id("claimId")? != claim || id("genesis")? != genesis {
        return Err(invalid("native archive release scope changed"));
    }
    Ok(Some(id("releaseId")?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_window_release_is_required_and_old_absolute_gc_draft_is_rejected() {
        let claim = Hash64::from_u64_word(3);
        let genesis = Hash64::from_u64_word(4);
        let release = Hash64::from_u64_word(5);
        let mut doc = serde_json::json!({"version":3,"claimId":claim,"genesis":genesis,"releaseId":release,"release":false});
        assert_eq!(release_authority(&doc, claim, genesis).unwrap(), None);
        doc["release"] = true.into();
        assert_eq!(release_authority(&doc, claim, genesis).unwrap(), Some(release));
        doc["version"] = 2.into();
        assert_eq!(release_authority(&doc, claim, genesis).unwrap_err().kind(), io::ErrorKind::Unsupported);
        doc["version"] = 3.into();
        assert!(release_authority(&doc, Hash64::from_u64_word(6), genesis).is_err());
        doc["releaseId"] = serde_json::Value::Null;
        assert!(release_authority(&doc, claim, genesis).is_err());
    }
    #[test]
    fn new_original_rechecks_payloads_written_since_last_sweep() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let hot = root.join("hot");
        let cold = root.join("cold");
        std::fs::create_dir(&hot).unwrap();
        std::fs::create_dir(&cold).unwrap();
        let params = kaspa_consensus_core::config::params::TESTNET_PARAMS.clone();
        let plan = Plan {
            version: 1,
            genesis: params.genesis.hash,
            maximum_total_claims: 2,
            maximum_live_claims: 1,
            maximum_payload_bytes_per_claim: 128,
            pairs: vec![Pair { directory: hot.clone(), backup: cold }],
        };
        std::fs::write(root.join("managed-court-archives-v1.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
        let mut gc = Controller::open(root, &params).unwrap().unwrap();
        assert!(!gc.admit_original(129).unwrap());
        assert!(gc.admit_original(128).unwrap());
        let claim = Hash64::from_u64_word(72);
        std::fs::write(hot.join(format!("original-{claim}.tiles")), [1; 32]).unwrap();
        assert!(gc.admission_available());
        assert!(!gc.admit_original(128).unwrap());
        assert!(!gc.admission_available());
    }

    #[test]
    fn retained_case_over_capacity_does_not_hide_independently_collectible_claims() {
        let temp = tempfile::tempdir().unwrap();
        let hot = temp.path().join("hot");
        let cold = temp.path().join("cold");
        std::fs::create_dir(&hot).unwrap();
        std::fs::create_dir(&cold).unwrap();
        let claims = [Hash64::from_u64_word(91), Hash64::from_u64_word(92)];
        for claim in claims {
            std::fs::write(hot.join(format!("original-{claim}.tiles")), [1, 2, 3, 4]).unwrap();
        }
        let mut controller = Controller {
            root: temp.path().into(),
            plan: Plan {
                version: 1,
                genesis: Hash64::from_u64_word(93),
                maximum_total_claims: 10,
                maximum_live_claims: 1,
                maximum_payload_bytes_per_claim: 2,
                pairs: vec![Pair { directory: hot, backup: cold }],
            },
            id: Hash64::from_u64_word(94),
            claims: BTreeMap::new(),
            pending_claims: BTreeMap::new(),
            after: None,
            last_poll: None,
            last_warning: None,
            admission_capacity: false,
        };
        let (live, over_capacity) = controller.discover().unwrap();
        assert!(over_capacity);
        assert_eq!(live.keys().copied().collect::<Vec<_>>(), claims);
        assert!(!controller.admission_available());

        controller.plan.maximum_live_claims = 3;
        controller.plan.maximum_total_claims = 3;
        controller.claims.insert(claims[0], 0);
        assert!(controller.has_admission_capacity(&live, false), "one journaled live claim occupies one slot");
        controller.claims.insert(Hash64::from_u64_word(95), 0);
        assert!(!controller.has_admission_capacity(&live, false), "unjournaled live payload needs the last slot");
        assert!(!controller.has_admission_capacity(&BTreeMap::new(), true));
    }
    #[test]
    fn restart_recovers_pending_claims_and_keeps_completed_slots_charged() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let hot = root.join("hot");
        let cold = root.join("cold");
        std::fs::create_dir(&hot).unwrap();
        std::fs::create_dir(&cold).unwrap();
        let params = kaspa_consensus_core::config::params::TESTNET_PARAMS;
        let plan = Plan {
            version: 1,
            genesis: params.genesis.hash,
            maximum_total_claims: 2,
            maximum_live_claims: 2,
            maximum_payload_bytes_per_claim: 4,
            pairs: vec![Pair { directory: hot, backup: cold }],
        };
        std::fs::write(root.join("managed-court-archives-v1.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
        let controller = Controller::open(root, &params).unwrap().unwrap();
        let pending = Hash64::from_u64_word(101);
        let completed = Hash64::from_u64_word(102);
        for (index, claim) in [pending, completed].into_iter().enumerate() {
            retain_once(
                root,
                &format!("managed-gc-claim-{}-{index}", controller.id),
                &serde_json::to_vec(&ManagedClaim { claim, pair: 0 }).unwrap(),
            )
            .unwrap();
        }
        retain_once(root, &format!("managed-gc-done-{completed}"), b"{}").unwrap();

        let reopened = Controller::open(root, &params).unwrap().unwrap();
        assert_eq!(reopened.pending_claims, BTreeMap::from([(pending, 0)]));
        let (live, exceeded) = reopened.discover().unwrap();
        assert!(live.is_empty());
        assert!(!reopened.has_admission_capacity(&live, exceeded));
    }

    #[test]
    fn discovery_accepts_only_canonical_managed_claim_payloads() {
        let claim = Hash64::from_u64_word(83);
        for name in [format!("original-{claim}.tiles"), format!("original-{claim}.jsonl"), format!("panel-{claim}.jsonl")] {
            assert_eq!(claim_name(&name), Some(claim));
        }
        for name in [
            format!("g14-{claim}.jsonl"),
            format!("panel-{claim}.jsonl.old"),
            format!("original-{claim}.intent"),
            "original-12.tiles".into(),
        ] {
            assert_eq!(claim_name(&name), None);
        }
    }
}
