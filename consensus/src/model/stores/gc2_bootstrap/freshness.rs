//! Process-local RFC-0018 synchronization and external-publication policy.
//! Never used by header validation, block execution, or historical replay.
use super::{invalid, unavailable, installed, Gc2Profile, Hash64, Params};
use std::{
    io,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Supplied only by the operator's pinned four-source document. Attribution
/// does not confer authority on a peer, BFT signer, or downloaded snapshot.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Adoption {
    network: String,
    genesis: Hash64,
    profile: Hash64,
    block: Hash64,
    source: String,
    procedure: String,
    maximum_age_ms: u64,
    #[serde(default)]
    recovery: Option<super::recovery::Recovery>,
    #[serde(default)]
    pub(super) trust: Option<super::trust::Input>,
}

#[derive(Debug)]
pub(super) struct Window {
    started: Instant,
    initial_ms: u64,
    origin_ms: u64,
    exclusive_ms: u64,
    held: AtomicBool,
}

pub(super) fn now_ms() -> io::Result<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .ok_or_else(|| unavailable("GC2 checkpoint clock unavailable"))
}

impl Adoption {
    pub fn post_activation(&self) -> bool { self.recovery.is_some() }

    pub(super) fn generation(&self, params:&Params, profile:Gc2Profile, sources:&[super::Source;4]) -> io::Result<Option<Arc<super::recovery::Generation>>> {
        self.recovery.as_ref().map(|r| {
            let mut generation = r.load(params, profile, self.block, sources)?;
            if let Some(input) = &self.trust {
                generation.protect_trust_input(input)?;
            }
            Ok(Arc::new(generation))
        }).transpose()
    }

    pub(super) fn validate(&self, params: &Params, profile: Gc2Profile) -> io::Result<(Instant, u64)> {
        if self.network != params.net.to_string() || self.genesis != params.genesis.hash
            || self.profile != profile.id() || (self.block != profile.manifest().bootstrap.block) != self.post_activation()
            || self.maximum_age_ms == 0
            || [&self.source, &self.procedure].iter().any(|s| {
                s.trim().is_empty() || s.len() > 1024 || s.chars().any(char::is_control)
            })
        {
            return Err(invalid("invalid GC2 checkpoint adoption or network/profile mismatch"));
        }
        Ok((Instant::now(), now_ms()?))
    }

    pub(super) fn bind(&self, origin_ms: u64, started: (Instant, u64)) -> io::Result<Arc<Window>> {
        self.window(origin_ms, started, false)
    }

    // Kept held for the lifetime of this process. Only a physically
    // rechecked VERIFIED owner can reopen, never an import or an upgrade.
    pub(super) fn window(&self, origin_ms: u64, (started, initial_ms): (Instant, u64), held: bool) -> io::Result<Arc<Window>> {
        let exclusive_ms = origin_ms.checked_add(self.maximum_age_ms)
            .filter(|&end| origin_ms != 0 && end < u64::MAX)
            .ok_or_else(|| invalid("invalid GC2 checkpoint timestamp or maximum age"))?;
        let window = Arc::new(Window { started, initial_ms, origin_ms, exclusive_ms, held: AtomicBool::new(held) });
        if !held { window.ready()?; }
        Ok(window)
    }
}

impl Window {
    pub(super) fn bounds(&self) -> (u64,u64) { (self.origin_ms,self.exclusive_ms) }

    fn within_deadline(&self, end: u64) -> bool {
        let end = end.min(self.exclusive_ms);
        // The original header timestamp is authoritative. Audit, sleep and
        // restart do not grant another maximum_age_ms. A backwards wall step
        // cannot extend the monotonic upper bound within this process.
        self.origin_ms <= self.initial_ms
            && now_ms().is_ok_and(|ms| (self.origin_ms..end).contains(&ms))
            && Instant::now().checked_duration_since(self.started)
                .is_some_and(|elapsed| elapsed < Duration::from_millis(end.saturating_sub(self.initial_ms)))
    }

    // Only a stopped reader can wait on this clock. No lease or sync
    // capability is restored by the remaining time on the original pin.
    pub(super) fn stopped_review_wait(&self, end: u64) -> io::Result<()> {
        if !self.held.load(Ordering::Acquire) || !self.within_deadline(end) {
            return Err(unavailable("GC2 stopped review is outside its original adoption window"));
        }
        Ok(())
    }

    pub(super) fn ready(&self) -> io::Result<()> {
        if !self.within_deadline(self.exclusive_ms) {
            self.held.store(true, Ordering::Release);
        }
        if self.held.load(Ordering::Acquire) {
            return Err(unavailable("GC2 checkpoint stale or clock unavailable; sync and external finality held pending independent re-adoption"));
        }
        Ok(())
    }
}

fn window_required(public: bool, version: u16, pruned: bool, installed: bool) -> bool {
    public || (pruned && version == 2) || installed
}

pub(crate) fn ready(params: &Params, pruned: bool) -> io::Result<()> {
    super::trust::ready(params, true)?;
    let Some(profile) = params.isolated_gc2_profile() else { return Ok(()) };
    // An old isolated archival profile can have no adopted operational
    // window. An explicit window, even in isolation, is never ignored.
    let has_window = super::VERIFIED.get().is_some_and(|v| v.profile == profile.id() && v.window.is_some());
    if !window_required(profile.public_activation_id().is_some(), profile.manifest().version, pruned, has_window) {
        return Ok(());
    }
    let proof = installed(profile)?;
    proof.window.as_ref().ok_or_else(|| unavailable("GC2 public/pruned operation requires a pinned predecessor (v2) or recovery generation (v3)"))?.ready()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archival_replay_still_requires_public_or_explicit_windows_and_pruned_v2_requires_adoption() {
        assert!(!window_required(false, 2, false, false));
        assert!(window_required(false, 2, true, false));
        for pruned in [true, false] {
            for version in [2, 3] {
                assert!(window_required(true, version, pruned, false));
                assert!(window_required(false, version, pruned, true));
            }
        }
    }

    #[test]
    fn adoption_never_extends_the_original_window_on_restart_or_clock_failure() {
        let now=now_ms().unwrap();
        let policy=Adoption{
            network:"test".into(),genesis:Hash64::from_u64_word(1),profile:Hash64::from_u64_word(2),
            block:Hash64::from_u64_word(3),source:"operator".into(),procedure:"independent".into(),
            maximum_age_ms:60000,recovery:None,trust:None,
        };
        let start=Instant::now();
        assert!(policy.bind(now-60000,(start,now)).is_err());
        assert!(policy.bind(now+1,(start,now)).is_err());
        assert!(policy.bind(u64::MAX,(start,now)).is_err());
        let stopped=policy.window(now-60000,(start,now),true).unwrap();
        assert_eq!(stopped.bounds(), (now-60000, now));
        assert!(stopped.ready().is_err());
        assert!(stopped.stopped_review_wait(u64::MAX).is_err());
        let live_window = policy.window(now-100,(start,now),true).unwrap();
        live_window.stopped_review_wait(now+59000).unwrap();
        assert!(live_window.stopped_review_wait(now).is_err());
        assert!(live_window.ready().is_err());
        let elapsed = start.checked_sub(Duration::from_secs(61)).unwrap();
        assert!(policy.window(now-100,(elapsed,now),true).unwrap().stopped_review_wait(u64::MAX).is_err());
        assert!(policy.window(u64::MAX,(start,now),true).is_err());
        let adopted=policy.bind(now-100,(start,now)).unwrap();
        assert_eq!(adopted.bounds(),(now-100,now+59900));
        assert!(adopted.stopped_review_wait(u64::MAX).is_err());
        adopted.held.store(true,Ordering::Release);
        assert!(adopted.ready().is_err());
    }
}
