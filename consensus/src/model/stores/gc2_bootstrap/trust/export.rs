//! Read-only input for the isolated v1 candidate export. This reader
//! cannot install a guard, approve a recovery, or publish a writer.
use super::*;
use companion::recovery::{Stamp, stamp};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::model::stores::gc2_bootstrap) struct Pin {
    manifest: PathBuf,
    operator_digest: Hash64,
}

pub(in crate::model::stores::gc2_bootstrap) struct Original {
    pub(in crate::model::stores::gc2_bootstrap) anchor: ManifestV1,
    path: PathBuf,
    file: File,
    identity: Stamp,
    started: Instant,
    utc: u64,
    authenticated: Option<(u64, u64)>,
}

impl Pin {
    pub(in crate::model::stores::gc2_bootstrap) fn open(&self, params: &Params, profile: Gc2Profile) -> io::Result<Original> {
        if !params.is_paid_devnet()
            || profile.public_activation_id().is_some()
            || params.isolated_gc2_profile() != Some(profile)
            || super::super::VERIFIED.get().is_some()
        {
            return Err(invalid("pinned export requires a separate isolated audit process"));
        }
        let release = release(params)?.ok_or_else(|| invalid("no independent release for the export"))?;
        if release.params != params.consensus_params_id() || release.genesis != profile.manifest().genesis {
            return Err(invalid("export release differs from installed settings"));
        }
        let original = self.capture(release, profile.id(), super::super::freshness::now_ms()?)?;
        if !profile.active_at(original.anchor.daa) {
            return Err(invalid("export anchor precedes profile activation"));
        }
        Ok(original)
    }

    fn capture(&self, release: Release, policy: Hash64, utc: u64) -> io::Result<Original> {
        let started = Instant::now();
        let identity = stamp(&self.manifest, false)?;
        let file = File::open(&self.manifest)?;
        mounted::same(&file, &self.manifest)?;
        let anchor = read(&self.manifest)?;
        anchor.check_pins(release, self.operator_digest)?;
        if anchor.roots.policy != policy || anchor.issued_ms > utc || anchor.expires_ms <= utc {
            return Err(invalid("export origin differs from its active profile or time window"));
        }
        let original = Original { anchor, path: self.manifest.clone(), file, identity, started, utc, authenticated: None };
        original.confirm_source()?;
        Ok(original)
    }
}

impl Original {
    fn confirm_source(&self) -> io::Result<()> {
        mounted::same(&self.file, &self.path)?;
        if read(&self.path)? != self.anchor || stamp(&self.path, false)? != self.identity {
            return Err(invalid("export origin changed during inspection"));
        }
        mounted::same(&self.file, &self.path)
    }

    fn check_time(&self, protected: u64, now: u64) -> io::Result<()> {
        let high_water = self.authenticated.map_or(self.utc, |(_, checked)| checked);
        let end = self.anchor.bootstrap_until(protected, now, high_water, self.anchor.expires_ms)?;
        if self.started.elapsed() >= Duration::from_millis(end.saturating_sub(self.utc)) {
            return Err(unavailable("export origin expired during the audit"));
        }
        Ok(())
    }

    // Called only after the actual served point, clocks and all roots match.
    pub(in crate::model::stores::gc2_bootstrap) fn authenticate(&mut self, protected: u64) -> io::Result<()> {
        let now = super::super::freshness::now_ms()?;
        self.confirm_source()?;
        self.check_time(protected, now)?;
        self.authenticated = Some((protected, now));
        Ok(())
    }

    pub(in crate::model::stores::gc2_bootstrap) fn confirm(&self) -> io::Result<()> {
        let (protected, _) = self.authenticated.ok_or_else(|| invalid("missing protected export header"))?;
        self.confirm_source()?;
        self.check_time(protected, super::super::freshness::now_ms()?)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_candidate_needs_both_pins_and_the_same_unexpired_original_through_export() {
        let directory = kaspa_database::utils::get_kaspa_tempdir();
        let root = directory.path().canonicalize().unwrap();
        let fixture = super::super::tests::local(&root);
        let now = super::super::super::freshness::now_ms().unwrap();
        let anchor = ManifestV1 { issued_ms: now - 10, expires_ms: now + 60000, ..fixture.manifest };
        let policy = anchor.roots.policy;
        let release = Release { digest: anchor.digest().unwrap(), ..fixture.release };
        let mut pin = Pin { manifest: root.join("origin"), operator_digest: release.digest };
        fs::write(&pin.manifest, borsh::to_vec(&anchor).unwrap()).unwrap();
        assert!(pin.capture(fixture.release, policy, now).is_err());
        assert!(pin.capture(release, Hash64::default(), now).is_err());
        assert!(pin.capture(release, policy, now - 11).is_err());
        assert!(pin.capture(release, policy, anchor.expires_ms).is_err());
        pin.operator_digest = fixture.release.digest;
        assert!(pin.capture(release, policy, now).is_err());
        pin.operator_digest = release.digest;
        let mut observed = pin.capture(release, policy, now).unwrap();
        assert!(observed.confirm().is_err());
        assert!(observed.authenticate(now).is_err());
        let protected = now - 11;
        observed.authenticate(protected).unwrap();
        observed.confirm().unwrap();
        assert!(observed.check_time(protected, now - 1).is_err());
        assert!(observed.check_time(protected, anchor.expires_ms).is_err());
        fs::rename(&pin.manifest, root.join("prior")).unwrap();
        fs::write(&pin.manifest, borsh::to_vec(&anchor).unwrap()).unwrap();
        assert!(observed.confirm().is_err());
        assert!(!root.join(HEALTHY).exists());
        assert!(!root.join(companion::OWNER).exists());
    }
}
