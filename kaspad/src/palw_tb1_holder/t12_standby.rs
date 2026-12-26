//! Optional co-hosting of two individually entitled public T12 candidates.
//! Selection, VSS, custody locking and fee checks use the normal holder.
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::generation::Rules;
use std::path::PathBuf;

fn disjoint(a: &[PathBuf], b: &[PathBuf]) -> io::Result<()> {
    for left in a {
        let lm = left.metadata()?;
        for right in b {
            let rm = right.metadata()?;
            if left.starts_with(right) || right.starts_with(left) || (lm.dev(), lm.ino()) == (rm.dev(), rm.ino()) {
                return Err(io::Error::other("T12 candidate custody or archive overlaps an existing holder"));
            }
        }
    }
    Ok(())
}

impl ConfiguredHolder {
    pub(crate) fn open_t12_standby(&self, params: &Params, dir: &Path) -> io::Result<Self> {
        if !Rules::public_edge_active_at(params, u64::MAX - 1) || params.is_paid_devnet() {
            return Err(io::Error::other("T12 standby requires the public EDGE profile"));
        }
        let Worker::Successor(primary) = &self.worker else {
            return Err(io::Error::other("missing primary common holder"));
        };
        let roots = |h: &Self| h.managed_gc.as_ref().ok_or_else(|| io::Error::other("missing managed archive"))?.storage_roots();
        let first = roots(self)?;
        disjoint(&first, &[dir.canonicalize()?])?;
        let mut other = Self::open(params, dir)?;
        let Worker::Successor(standby) = &other.worker else {
            return Err(io::Error::other("missing standby common holder"));
        };
        disjoint(&first, &roots(&other)?)?;
        primary.check_pair(standby)?;
        other.service_name = "palw-tb1-common-standby";
        Ok(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standby_storage_must_not_shadow_incumbent_even_through_alias() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("incumbent");
        let b = dir.path().join("standby");
        std::fs::create_dir_all(a.join("journal")).unwrap();
        std::fs::create_dir(&b).unwrap();
        let first = [a.canonicalize().unwrap()];
        disjoint(&first, &[b.canonicalize().unwrap()]).unwrap();
        std::os::unix::fs::symlink(&a, b.join("alias")).unwrap();
        assert!(disjoint(&first, &[b.join("alias").canonicalize().unwrap()]).is_err());
        assert!(disjoint(&first, &[a.join("journal").canonicalize().unwrap()]).is_err());
    }
    #[test]
    fn standby_flag_requires_the_incumbent_and_is_never_default() {
        let run = |args: Vec<&str>| crate::args::cli().try_get_matches_from(args);
        assert!(run(vec!["kaspad", "--palw-tb1-standby-dir=/b"]).is_err());
        assert!(!run(vec!["kaspad"]).unwrap().contains_id("palw-tb1-standby-dir"));
        let m = run(vec!["kaspad", "--palw-tb1-custody-dir=/a", "--palw-tb1-standby-dir=/b"]).unwrap();
        assert_eq!(m.get_one::<String>("palw-tb1-standby-dir").unwrap(), "/b");
    }
}
