//! Live private VSS for selected-edge contracts. This type cannot publish a
//! legacy Ready, vote or release. Its purpose-specific custody is never opened
//! by the old assignment-only path.
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::Projection;
use std::path::PathBuf;

pub struct Exchange<'a> {
    epoch: &'a CommonVssEpoch,
    projection: &'a Projection,
    native: &'a dyn ConsensusApi,
    seat: usize,
    lanes: [Option<(PathBuf, Hash64, u64, u64)>; 3],
}

fn provision(
    root: &Path,
    dir: &Path,
    round: Hash64,
    seat: usize,
    storage: &[u8; 32],
    current: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let marker = dir.with_extension("provisioned");
    let root_fd = lock_directory(root, true)?;
    let check = || {
        read_input::<4>(dir, round, "coeff", seat, seat, seat, storage)?;
        finish_publication(&root_fd, dir, &marker, &round.as_bytes())?;
        current()
    };
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && meta.mode() & 0o077 == 0 => return check(),
        Ok(_) => return Err(invalid("invalid selected-edge custody directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&marker) {
        Ok(_) => return Err(invalid("previously provisioned selected-edge custody is missing")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    current()?;
    let tmp = tempfile::tempdir_in(root)?;
    std::fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let bytes = fresh_dealer_coefficients()?;
    let record = entry(tmp.path(), round, b"coeff", seat, seat, seat);
    save(&record, storage, &bytes, decode_fields::<4>(&bytes)?)?;
    retain_once(tmp.path(), PENDING_MARKER, &round.as_bytes())?;
    current()?;
    std::fs::rename(tmp.path(), dir)?;
    check()
}

impl<'a> Exchange<'a> {
    pub fn open(
        root: &Path,
        native: &'a dyn ConsensusApi,
        epoch: &'a CommonVssEpoch,
        projection: &'a Projection,
        seat: usize,
        storage: &[u8; 32],
    ) -> io::Result<Self> {
        if seat >= 4 {
            return Err(invalid("unknown selected-edge seat"));
        }
        let windows = projection.exchange_windows(native, epoch)?;
        let mut lanes = std::array::from_fn(|_| None);
        for (p, window) in windows.into_iter().enumerate() {
            let Some((round, cut, release)) = window else { continue };
            let dir = root.join(format!("edge-vss-{round}"));
            provision(root, &dir, round, seat, storage, || projection.check_view(native))?;
            lanes[p] = Some((dir, round, cut, release));
        }
        projection.check_view(native)?;
        Ok(Self { native, projection, epoch, seat, lanes })
    }

    pub fn deadlines(&self) -> [Option<(u64, u64)>; 3] {
        self.lanes.each_ref().map(|lane| lane.as_ref().map(|(_, _, cut, release)| (*cut, *release)))
    }

    fn lane(&self, p: usize) -> io::Result<(&Path, Hash64)> {
        self.lanes
            .get(p)
            .and_then(Option::as_ref)
            .map(|(dir, id, _, _)| (dir.as_path(), *id))
            .ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    pub fn cross_available(&self, p: usize, dealer: usize, storage: &[u8; 32]) -> io::Result<bool> {
        let (dir, round) = self.lane(p)?;
        cross_row_available_at(dir, round, dealer, self.seat, storage)
    }

    pub fn transfer(
        &self,
        p: usize,
        cross_dealer: Option<usize>,
        sender: usize,
        recipient: usize,
        keys: [MLDSA87VerificationKey; 2],
        own: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        let (dir, round) = self.lane(p)?;
        for (seat, key) in [sender, recipient].into_iter().zip(&keys) {
            let bytes = key.as_slice().try_into().map_err(|_| invalid("invalid selected-edge key"))?;
            if self.epoch.channels.get(seat).map(|row| row[p]) != Some(channel_commitment(bytes)) {
                return Err(invalid("selected-edge channel differs from authorized binding"));
            }
        }
        let current = || self.projection.check_view(self.native);
        current()?;
        transfer_checked(dir, round, round, cross_dealer, sender, recipient, self.seat, keys, own, storage, stream, Some(&current))?;
        current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_restart_never_replaces_a_lost_or_different_round() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("round");
        let id = Hash64::from_u64_word;
        let open = |round, key| provision(root.path(), &dir, id(round), 0, &[key; 32], || Ok(()));
        assert!(provision(root.path(), &dir, id(1), 0, &[2; 32], || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(!dir.exists());
        open(1, 2).unwrap();
        open(1, 2).unwrap();
        assert!(open(2, 2).is_err());
        assert!(open(1, 3).is_err());
        std::fs::rename(&dir, root.path().join("retained")).unwrap();
        assert!(open(1, 2).is_err());
        assert!(!dir.exists());
    }
}
