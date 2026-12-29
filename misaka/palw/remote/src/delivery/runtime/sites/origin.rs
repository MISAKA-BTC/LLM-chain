//! Durable per-original opt-in for workers. The marker is an identity
//! fence. It never serves as an attempt counter or a chain clock.
use super::*;
use kaspa_hashes::Hash64;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

pub(super) struct Origin {
    marker: PathBuf,
    id: Hash64,
}

fn regular(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        _ => Err(bad()),
    }
}

impl Origin {
    fn key(&self, inv: &Inventory, file: &File) -> io::Result<[u8; 32]> {
        let held = file.metadata()?;
        let named = regular(&inv.directory.join("spent"))?.ok_or_else(bad)?;
        if !held.is_file() || (held.dev(), held.ino()) != (named.dev(), named.ino()) || !fs::symlink_metadata(&inv.directory)?.is_dir()
        {
            return Err(bad());
        }
        // Preserve the existing archive marker encoding.
        Ok(digest(&borsh::to_vec(&(1u8, self.id, inv.hash, held.dev(), held.ino()))?))
    }
    fn verify(&self, inv: &Inventory, spent: &File) -> io::Result<()> {
        let expected = self.key(inv, spent)?;
        let mut file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.marker)?;
        let m = file.metadata()?;
        let mut bytes = [0; 32];
        if !m.is_file() || m.len() != 32 {
            return Err(bad());
        }
        file.read_exact(&mut bytes)?;
        if bytes != expected || file.read(&mut [0])? != 0 {
            return Err(bad());
        }
        Ok(())
    }
}

impl Site {
    pub(in crate::delivery::runtime) fn verify_origin(&self, inv: &Inventory, spent: &File) -> io::Result<()> {
        if let Some(origin) = &self.origin {
            origin.verify(inv, spent)?;
        }
        Ok(())
    }
}

impl DeliveryRun {
    fn attach_origin(mut self, marker: PathBuf, id: Hash64) -> io::Result<Self> {
        let origin = Origin { marker, id };
        let (spent, _, _) = self.read_spent(now)?;
        if regular(&origin.marker)?.is_none() {
            let parent = origin.marker.parent().ok_or_else(bad)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(&origin.key(&self.0, &spent)?)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&origin.marker).map_err(|e| e.error)?;
            File::open(parent)?.sync_all()?;
        }
        origin.verify(&self.0, &spent)?;
        Arc::get_mut(&mut self.0).ok_or_else(bad)?.site.as_mut().ok_or_else(bad)?.origin = Some(origin);
        Ok(self)
    }

    pub(super) fn archive_site(directory: &Path, reservation: Hash64) -> io::Result<Option<Self>> {
        let path = directory.join("archive-delivery-v1.json");
        let marker = directory.join(format!(".archive-delivery-v1-{reservation}.origin"));
        if regular(&path)?.is_none() {
            if regular(&marker)?.is_some() {
                return Err(bad());
            }
            return match fs::symlink_metadata(directory.join("archive-delivery-v1.json.delivery-usage")) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
                Ok(_) => Err(bad()),
            };
        }
        let run = Self::open_site(&path)?;
        let site = run.0.site.as_ref().ok_or_else(bad)?;
        let job = reservation.to_string();
        if !site.shared.paths.iter().enumerate().any(|(i, route)| {
            let row = &site.shared.cold[route.cold];
            site.owners[i] == site.id && row.job == job && row.kind == "archive"
        }) {
            return Err(bad());
        }
        run.attach_origin(marker, reservation).map(Some)
    }
}
