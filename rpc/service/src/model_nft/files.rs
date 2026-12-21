//! The operator supplies a trusted local directory. No user-provided path,
//! URL, extension or network fetch is accepted from RPC clients.
use std::{
    fs::OpenOptions,
    io::{self, Read},
    path::Path,
};

pub(super) fn identifier(s: &str) -> bool {
    s.len() == 128 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && s.bytes().any(|b| b != b'0')
}

pub(super) fn bundle(dir: &Path, model: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid local metadata source");
    if !identifier(model) || !dir.is_absolute() || !dir.symlink_metadata()?.is_dir() {
        return Err(invalid());
    }
    let path = dir.join(format!("{model}.json"));
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() || m.len() == 0 || m.len() > limit as u64 => return Err(invalid()),
        _ => {}
    }
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.read(true).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit as u64 {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(meta.len() + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(invalid());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_paths_aliases_and_malformed_ids() {
        let id = "ab".repeat(64);
        assert!(identifier(&id));
        for s in ["0".repeat(128), "ab".repeat(65), "12".repeat(63), id.to_uppercase(), "../".repeat(43), format!("{}.", &id[..127])] {
            assert!(!identifier(&s));
        }
        assert!(bundle(Path::new("."), &id, 8).is_err());
    }

    #[test]
    fn absent_oversized_empty_and_linked_bundles_do_not_produce_display_data() {
        let dir = std::env::temp_dir().join(format!(
            "misaka-nft-read-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let id = "12".repeat(64);
        let path = dir.join(format!("{id}.json"));
        assert_eq!(bundle(&dir, &id, 2).unwrap(), None);
        fs::write(&path, b"").unwrap();
        assert!(bundle(&dir, &id, 2).is_err());
        fs::write(&path, b"{}").unwrap();
        assert!(bundle(&dir, &id, 1).is_err());
        assert_eq!(bundle(&dir, &id, 2).unwrap().unwrap(), b"{}");
        #[cfg(unix)]
        {
            let alias = "ab".repeat(64);
            let link = dir.join(format!("{alias}.json"));
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(bundle(&dir, &alias, 2).is_err());
            fs::remove_file(link).unwrap();
        }
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
