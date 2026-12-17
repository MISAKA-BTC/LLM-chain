//! Accept the operator's one reviewed block after expensive profile setup and RPC connection.
use super::{CliError, Hash64, error};
use std::{
    fs::OpenOptions,
    io::{ErrorKind, Read},
    os::unix::fs::{FileTypeExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

#[derive(Debug, clap::Args)]
pub(crate) struct ReviewedBlock {
    /// The exact reviewed current selected block.
    #[arg(long, required_unless_present = "pinned_block_file", conflicts_with = "pinned_block_file")]
    pub(crate) pinned_block: Option<Hash64>,
    /// Read one reviewed block from a file or FIFO after RPC initialization (60 seconds).
    #[arg(long)]
    pub(crate) pinned_block_file: Option<std::path::PathBuf>,
}

impl ReviewedBlock {
    pub(crate) async fn resolve_at(&self, node: &crate::wallet::NodeView) -> Result<Hash64, CliError> {
        use kaspa_rpc_core::api::rpc::RpcApi;
        let pin = self.resolve().await?;
        if self.pinned_block_file.is_some() && node.client.get_block_dag_info().await.map_err(error)?.sink != pin {
            return Err(error("MAD2_PIN_STALE_BEFORE_SIGNING: reviewed block differs from current selected sink"));
        }
        Ok(pin)
    }

    pub(crate) async fn resolve(&self) -> Result<Hash64, CliError> {
        receive_named(self.pinned_block, self.pinned_block_file.as_deref(), Duration::from_secs(60), "MAD2_PIN_INPUT_READY").await
    }
}

pub(super) async fn receive(direct: Option<Hash64>, path: Option<&Path>, timeout: Duration) -> Result<Hash64, CliError> {
    receive_named(direct, path, timeout, "TB1_PIN_INPUT_READY").await
}

async fn receive_named(direct: Option<Hash64>, path: Option<&Path>, timeout: Duration, ready: &str) -> Result<Hash64, CliError> {
    let path = match (direct, path) {
        (Some(pin), None) => return Ok(pin),
        (None, Some(path)) => path,
        _ => return Err(error("specify exactly one reviewed block source")),
    };
    let mut input = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).map_err(error)?;
    let kind = input.metadata().map_err(error)?.file_type();
    if !kind.is_file() && !kind.is_fifo() {
        return Err(error("reviewed block input must be a regular file or pipe"));
    }
    // Opening the FIFO before notifying the coordinator lets it connect a nonblocking writer.
    eprintln!("{ready}");
    let end = tokio::time::Instant::now() + timeout;
    let mut bytes = Vec::with_capacity(129);
    let mut chunk = [0; 130];
    loop {
        if tokio::time::Instant::now() >= end {
            return Err(error("timed out waiting for a complete reviewed block"));
        }
        match input.read(&mut chunk) {
            Ok(0) if kind.is_file() || !bytes.is_empty() => break,
            Ok(0) => (),
            Ok(n) => {
                if bytes.len() + n > 129 {
                    return Err(error("oversized reviewed block"));
                }
                bytes.extend_from_slice(&chunk[..n]);
                continue;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => (),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(error(e)),
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let hash = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    if hash.len() != 128 || !hash.iter().all(u8::is_ascii_hexdigit) {
        return Err(error("reviewed block requires exactly one 128-digit hexadecimal hash"));
    }
    std::str::from_utf8(hash).map_err(error)?.parse().map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::CString, fs, io::Write, os::unix::ffi::OsStrExt};

    #[tokio::test]
    async fn reviewed_tb1_block_requires_one_explicit_complete_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reviewed");
        let hex = "01".repeat(64);
        let timeout = Duration::from_secs(1);
        let pin = hex.parse().unwrap();
        assert_eq!(receive(Some(pin), None, timeout).await.unwrap(), pin);
        assert!(receive(None, None, timeout).await.is_err());
        assert!(receive(Some(pin), Some(&path), timeout).await.is_err());
        for bad in ["".to_string(), "01".repeat(63), "zz".repeat(64), format!("{hex}\n{hex}"), format!("{hex} ")] {
            fs::write(&path, bad).unwrap();
            assert!(receive(None, Some(&path), timeout).await.is_err());
        }
        for good in [hex.clone(), format!("{hex}\n")] {
            fs::write(&path, good).unwrap();
            assert_eq!(receive(None, Some(&path), timeout).await.unwrap(), pin);
        }
        fs::remove_file(&path).unwrap();
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(receive(None, Some(&path), Duration::from_millis(15)).await.is_err());
        let writer = std::thread::spawn({
            let path = path.clone();
            move || OpenOptions::new().write(true).open(path).unwrap().write_all(hex.as_bytes()).unwrap()
        });
        assert_eq!(receive(None, Some(&path), timeout).await.unwrap(), pin);
        writer.join().unwrap();
    }
}
