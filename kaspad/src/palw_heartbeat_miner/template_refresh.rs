//! New pool arrivals do not change the selected parent. Keep doing PoW while
//! checking for a nonempty body or a prepared close retaining all transfers.
//! The normal builder and heartbeat adapter are the only transaction selectors.
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::task::{JoinError, JoinHandle};

#[derive(Default, Clone)]
pub(super) struct Refresh(Arc<AtomicBool>);
impl Refresh {
    #[cfg(feature = "private-integration-clock")]
    pub(super) fn final_reply(&self, current: impl Fn() -> bool, verified: impl FnOnce() -> Option<u64>) -> Option<u64> {
        if !self.requested() || !current() {
            return None;
        }
        verified().filter(|_| current())
    }

    pub(super) fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(super) async fn join<T>(
        &self,
        mut grind: JoinHandle<T>,
        watch: bool,
        better: impl Future<Output = ()>,
    ) -> Result<T, JoinError> {
        if !watch {
            return grind.await;
        }
        tokio::select! {
            biased;
            result=&mut grind => result,
            ()=better => {
                // Stop only at the next normal cancellation boundary. A
                // solution returned by a running nonce window always wins.
                self.0.store(true,Ordering::Release);
                grind.await
            }
        }
    }
}

pub(super) async fn on_admission<F: Future<Output = bool>>(
    mut seen: (u64, u64),
    sample: impl Fn() -> (u64, u64),
    mut rebuild: impl FnMut() -> F,
) {
    loop {
        // Coalesce a group of arrivals. An unchanged or still ineligible
        // group does not interrupt the current nonce search.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let now = sample();
        if seen == now {
            continue;
        }
        seen = now;
        if rebuild().await {
            return;
        }
    }
}

/// An operator installs the packet by atomic rename. File metadata is only a
/// wake-up hint. Never authorize or publish anything based on a change here.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Install {
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

#[cfg(not(unix))]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Install {
    created: Option<std::time::SystemTime>,
    modified: std::time::SystemTime,
    len: u64,
}

pub(super) struct Mailboxes<'a> {
    paths: [Option<&'a std::path::Path>; 2],
    seen: [Option<Install>; 2],
}

impl<'a> Mailboxes<'a> {
    fn stamp(path: &std::path::Path) -> Option<Install> {
        let entry = std::fs::symlink_metadata(path).ok()?;
        if !entry.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Install { device: entry.dev(), inode: entry.ino(), changed: (entry.ctime(), entry.ctime_nsec()) })
        }
        #[cfg(not(unix))]
        {
            Some(Install { created: entry.created().ok(), modified: entry.modified().ok()?, len: entry.len() })
        }
    }

    // The miner owns this watch for one bounded nonce search. Packet
    // authority is profile-specific; refresh and final view checks are shared.
    pub(super) fn for_grind(
        params: &kaspa_consensus_core::config::params::Params,
        daa: u64,
        public_t12: bool,
        resident: Option<&'a std::path::Path>,
        operator: Option<&'a std::path::Path>,
    ) -> Option<Self> {
        if resident.is_none() && operator.is_none() {
            return None;
        }
        if !public_t12
            && (params.isolated_gc2_profile_at(daa).is_some()
                || !(params.autonomous_model_governance_at(daa) || params.is_paid_devnet()))
        {
            return None;
        }
        Self::before_read(resident, operator)
    }

    pub(super) fn before_read(resident: Option<&'a std::path::Path>, operator: Option<&'a std::path::Path>) -> Option<Self> {
        let paths = [resident, operator];
        if paths.iter().all(Option::is_none) {
            return None;
        }
        Some(Self { paths, seen: paths.map(|path| path.and_then(Self::stamp)) })
    }

    fn installed(&mut self) -> bool {
        // One normal rebuild reads both sources in authority order. Record
        // both stamps before testing either so simultaneous arrivals coalesce.
        let now = self.paths.map(|path| path.and_then(Self::stamp));
        let previous = std::mem::replace(&mut self.seen, now);
        now.into_iter().zip(previous).any(|(new, old)| new.is_some() && new != old)
    }

    pub(super) async fn on_install<F: Future<Output = bool>>(mut self, mut eligible: impl FnMut() -> F) {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if self.installed() && eligible().await {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "private-integration-clock")]
    #[test]
    fn final_window_keeps_only_verified_replies_for_the_original_parent() {
        let refresh = Refresh::default();
        assert_eq!(refresh.final_reply(|| true, || panic!("no refresh")), None);
        refresh.0.store(true, Ordering::Release);
        assert_eq!(refresh.final_reply(|| false, || panic!("parent moved")), None);
        assert_eq!(refresh.final_reply(|| true, || None), None);
        assert_eq!(refresh.final_reply(|| true, || Some(37)), Some(37));
        let checks = std::cell::Cell::new(0);
        assert_eq!(
            refresh.final_reply(
                || {
                    checks.set(checks.get() + 1);
                    checks.get() == 1
                },
                || Some(17)
            ),
            None
        );
    }

    use std::sync::atomic::AtomicUsize;
    #[tokio::test]
    async fn completed_solution_and_disabled_watch_never_discard_a_nonce() {
        let refresh = Refresh::default();
        let h = tokio::spawn(async { 7 });
        while !h.is_finished() {
            tokio::task::yield_now().await;
        }
        assert_eq!(refresh.join(h, true, async {}).await.unwrap(), 7);
        assert!(!refresh.requested());
        let h = tokio::spawn(async { 8 });
        assert_eq!(refresh.join(h, false, async { panic!("must not probe") }).await.unwrap(), 8);
        assert!(!refresh.requested());
    }

    #[tokio::test]
    async fn later_eligible_body_signals_only_at_a_window_boundary() {
        let refresh = Refresh::default();
        let child = refresh.clone();
        let work = tokio::spawn(async move {
            while !child.requested() {
                tokio::task::yield_now().await;
            }
            9
        });
        let sample = AtomicUsize::new(0);
        let probes = AtomicUsize::new(0);
        let better = on_admission(
            (0, 0),
            || match sample.fetch_add(1, Ordering::SeqCst) {
                0 => (0, 0),
                1 | 2 => (1, 0),
                _ => (1, 5),
            },
            || std::future::ready(probes.fetch_add(1, Ordering::SeqCst) == 1),
        );
        let answer = tokio::time::timeout(Duration::from_secs(5), refresh.join(work, true, better)).await.unwrap().unwrap();
        assert_eq!(answer, 9);
        assert!(refresh.requested());
        assert_eq!(probes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn existing_mailbox_removal_and_links_do_not_request_rebuilds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet.json");
        std::fs::write(&path, b"old").unwrap();
        let mut watch = Mailboxes::before_read(Some(&path), None).unwrap();
        assert!(!watch.installed());
        std::fs::remove_file(&path).unwrap();
        assert!(!watch.installed());
        let source = dir.path().join("pending");
        std::fs::write(&source, b"new").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&source, &path).unwrap();
            assert!(!watch.installed());
        }
        std::fs::rename(&source, &path).unwrap();
        assert!(watch.installed());
        assert!(!watch.installed());
        std::fs::write(&source, b"two").unwrap();
        std::fs::rename(&source, &path).unwrap();
        assert!(watch.installed(), "same-length atomic replacement must be visible");
        assert!(!watch.installed());
    }

    #[test]
    fn late_paid_install_after_committee_expiry_needs_no_governance_mailbox() {
        use kaspa_consensus_core::{
            Hash64,
            config::params::{ForkActivation, MAINNET_PARAMS},
            palw_tb1::mad2_profile::ModelGovernanceProfile,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resident.json");
        let pending = dir.path().join("pending");
        let profile = ModelGovernanceProfile {
            activation_daa: 100,
            full_protocol_daa: 90,
            admission_plan: Hash64::from_u64_word(1),
            policy_id: Hash64::from_u64_word(2),
            safety_assignment: Hash64::from_u64_word(3),
            resume_assignment: Hash64::from_u64_word(4),
            pause_sompi: 0,
            resume_sompi: 0,
            service_until_exclusive: 190,
            evidence_window_daa: 21,
            service_bond_sompi: 13,
            max_retirement_review_daa: 8,
            registered_hex64: true,
            service_grant: false,
            retirement_review_grant: false,
            retirement_grant: false,
        };
        let mut params = MAINNET_PARAMS;
        let daa = profile.service_until_exclusive;
        assert!(Mailboxes::for_grind(&params, daa, false, Some(&path), None).is_none());
        params.genesis.coinbase_payload = Box::leak(profile.autonomous_genesis_trailer().unwrap().into_boxed_slice());
        params.palw_full_protocol_v1 = Some(ForkActivation::new(profile.full_protocol_daa));
        params.palw_current_protocol_v1 = Some(ForkActivation::new(profile.activation_daa));
        params.palw_common_admission_v1 = params.palw_current_protocol_v1;
        assert!(Mailboxes::for_grind(&params, profile.activation_daa - 1, false, Some(&path), None).is_none());
        assert!(Mailboxes::for_grind(&params, daa, false, None, None).is_none());
        let operator = dir.path().join("operator.json");
        let mut paid = Mailboxes::for_grind(&params, daa, false, None, Some(&operator)).unwrap();
        let mut watch = Mailboxes::for_grind(&params, daa, false, Some(&path), None).unwrap();
        assert!(!watch.installed());
        std::fs::write(&pending, b"G14").unwrap();
        std::fs::rename(&pending, &operator).unwrap();
        assert!(paid.installed());
        assert!(!watch.installed());
        std::fs::write(&pending, b"Final").unwrap();
        std::fs::rename(&pending, &path).unwrap();
        assert!(watch.installed());
        assert!(!watch.installed());
        assert!(!paid.installed());

        // Historical Mainnet profiles keep their original refresh policy.
        let legacy = ModelGovernanceProfile { pause_sompi: 7, resume_sompi: 9, ..profile };
        params.genesis.coinbase_payload = Box::leak(legacy.genesis_trailer().unwrap().into_boxed_slice());
        assert!(params.mainnet_model_profile_at(daa).is_some());
        assert!(Mailboxes::for_grind(&params, daa, false, None, Some(&operator)).is_none());
    }

    #[test]
    fn ordinary_paid_install_is_visible_with_an_idle_resident_and_no_pool_change() {
        let dir = tempfile::tempdir().unwrap();
        let resident = dir.path().join("resident.json");
        let operator = dir.path().join("operator.json");
        let pending = dir.path().join("pending");
        let install = |path: &std::path::Path, bytes: &[u8]| {
            std::fs::write(&pending, bytes).unwrap();
            std::fs::rename(&pending, path).unwrap();
        };
        assert!(Mailboxes::before_read(None, None).is_none());
        install(&resident, b"stale");
        let mut watch = Mailboxes::before_read(Some(&resident), Some(&operator)).unwrap();
        assert!(!watch.installed());
        install(&operator, b"G14");
        assert!(watch.installed());
        assert!(!watch.installed());
        install(&operator, b"Final");
        assert!(watch.installed());
        install(&resident, b"next");
        assert!(watch.installed());
        install(&resident, b"next");
        install(&operator, b"Final");
        assert!(watch.installed());
        assert!(!watch.installed());
    }

    #[tokio::test]
    async fn late_packet_requires_eligible_rebuild_even_without_pool_activity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet.json");
        let watch = Mailboxes::before_read(Some(&path), None).unwrap();
        let refresh = Refresh::default();
        let signal = refresh.clone();
        let grind = tokio::spawn(async move {
            while !signal.requested() {
                tokio::task::yield_now().await;
            }
            19
        });
        let next = dir.path().join("pending");
        let probes = AtomicUsize::new(0);
        std::fs::write(&path, b"stale").unwrap();
        let check = watch.on_install(|| {
            let n = probes.fetch_add(1, Ordering::SeqCst);
            assert!(!refresh.requested());
            if n == 0 {
                std::fs::write(&next, b"ready").unwrap();
                std::fs::rename(&next, &path).unwrap();
            }
            std::future::ready(n == 1 && std::fs::read(&path).unwrap() == b"ready")
        });
        let result = tokio::time::timeout(Duration::from_secs(5), refresh.join(grind, true, check)).await.unwrap().unwrap();
        assert_eq!(result, 19);
        assert_eq!(probes.load(Ordering::SeqCst), 2);
        assert!(refresh.requested());
    }

    #[tokio::test]
    async fn refused_packet_is_not_retried_without_another_install() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet.json");
        let watch = Mailboxes::before_read(Some(&path), None).unwrap();
        std::fs::write(&path, b"denied").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let grind = tokio::spawn(async move {
            rx.recv().await.unwrap();
            tokio::time::sleep(Duration::from_millis(250)).await;
            assert!(rx.try_recv().is_err());
            29
        });
        let refresh = Refresh::default();
        let check = watch.on_install(|| {
            tx.send(()).unwrap();
            std::future::ready(false)
        });
        let result = tokio::time::timeout(Duration::from_secs(5), refresh.join(grind, true, check)).await.unwrap().unwrap();
        assert_eq!(result, 29);
        assert!(!refresh.requested());
    }
}
