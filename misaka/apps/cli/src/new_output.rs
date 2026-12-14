//! Write a new operator export without replacing an existing file.
use crate::{CliError, CliResult, exit};
use std::{fs::File, path::Path};

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

pub(crate) fn persist_new(path: &Path, write: impl FnOnce(&mut File) -> CliResult) -> CliResult {
    let directory = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    write(pending.as_file_mut())?;
    pending.as_file().sync_all().map_err(error)?;
    pending.persist_noclobber(path).map_err(error)?;
    // Unix also supports flushing the containing directory. Windows cannot
    // open a directory via File::open. The file itself was synced above.
    #[cfg(unix)]
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn incomplete_export_is_hidden_and_completed_export_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assignment");
        assert!(
            persist_new(&path, |f| {
                f.write_all(b"partial").map_err(error)?;
                Err(error("interrupted"))
            })
            .is_err()
        );
        assert!(!path.exists());
        persist_new(&path, |f| f.write_all(b"first").map_err(error)).unwrap();
        assert!(persist_new(&path, |f| f.write_all(b"second").map_err(error)).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"first");
    }
}
