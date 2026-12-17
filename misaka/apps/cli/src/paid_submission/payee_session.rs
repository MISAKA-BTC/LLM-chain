//! A native one-shot payee may connect before the single eligible EXEC parent.
//! No request, seed, or signature is exchanged in the readiness handshake.
//! An external signer retains the original stdin/stdout protocol.
use super::error;
use crate::{CliError, CliResult};
use std::{io::Write, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    task::JoinSet,
};

const ENV: &str = "MISAKA_NATIVE_PAYEE_HANDSHAKE_V1";
const STORE: &str = "MISAKA_NATIVE_PAYEE_JOURNAL_V1";
const READY: &[u8] = b"MISAKA-PAYEE-READY-1\n";
const TIMEOUT: Duration = Duration::from_secs(15);

pub(super) fn warming() -> bool {
    std::env::var_os(ENV).is_some_and(|v| v == "1")
}

/// A signer can finish ML-DSA and lose the tip (or its pipe) before the miner
/// gets the reply. Retain the exact bytes privately; the separate parent
/// response intent remains unresolved until live checks and IPC both succeed.
pub(super) fn sign_once(
    request: &impl serde::Serialize,
    sign: impl FnOnce() -> Result<Vec<u8>, CliError>,
) -> Result<Vec<u8>, CliError> {
    if !warming() {
        return sign();
    }
    let dir = std::env::var_os(STORE).ok_or_else(|| error("missing native PANEL signing directory"))?;
    retain_before_check(Path::new(&dir), request, sign)
}

fn retain_before_check(
    directory: &Path,
    request: &impl serde::Serialize,
    sign: impl FnOnce() -> Result<Vec<u8>, CliError>,
) -> Result<Vec<u8>, CliError> {
    use super::signing_journal::{Journal, Step, digest};
    let journal = Journal::open(directory, digest(request)?)?;
    match journal.begin("native-reply", request, 128 << 10)? {
        Step::Saved(bytes) => Ok(bytes),
        Step::Fresh(stage) => {
            let bytes = sign()?;
            stage.complete(&bytes)?;
            Ok(bytes)
        }
    }
}

pub(super) fn announce() -> CliResult {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(READY).and_then(|_| stdout.flush()).map_err(error)
}

fn spawn(program: &Path, args: &[String], journal: Option<&Path>) -> Result<Child, CliError> {
    let mut cmd = Command::new(program);
    cmd.args(args).env_remove(ENV).env_remove(STORE).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
    if let Some(dir) = journal {
        cmd.env(ENV, "1").env(STORE, dir);
    }
    cmd.spawn().map_err(error)
}

pub(super) fn start(program: &Path, args: &[String], journal: &Path) -> Result<Option<Child>, CliError> {
    let native = args.windows(2).any(|a| a[0] == "mining" && a[1] == "sign-paid-panel-direction")
        && program.is_absolute()
        && program.canonicalize().map_err(error)? == std::env::current_exe().and_then(|p| p.canonicalize()).map_err(error)?;
    if native { spawn(program, args, Some(journal)).map(Some) } else { Ok(None) }
}

pub(super) async fn ready(child: &mut Child) -> CliResult {
    let mut header = [0u8; READY.len()];
    let stdout = child.stdout.as_mut().ok_or_else(|| error("missing native PANEL stdout"))?;
    tokio::time::timeout(TIMEOUT, stdout.read_exact(&mut header)).await.map_err(error)?.map_err(error)?;
    if header != READY {
        return Err(error("native PANEL readiness handshake failed"));
    }
    alive(child)
}

pub(super) fn alive(child: &mut Child) -> CliResult {
    if child.try_wait().map_err(error)?.is_some() {
        return Err(error("native PANEL signer exited before authorization"));
    }
    Ok(())
}

pub(super) async fn exchange(program: &Path, args: &[String], warmed: Option<Child>, request: Vec<u8>) -> Result<Vec<u8>, CliError> {
    if request.len() > 8192 {
        return Err(error("PANEL payee request exceeds input limit"));
    }
    let mut child = match warmed {
        Some(child) => child,
        None => spawn(program, args, None)?,
    };
    let mut stdin = child.stdin.take().ok_or_else(|| error("PANEL signer stdin unavailable"))?;
    stdin.write_all(&request).await.map_err(error)?;
    drop(stdin);
    let mut reply = Vec::new();
    child
        .stdout
        .take()
        .ok_or_else(|| error("PANEL signer stdout unavailable"))?
        .take(16385)
        .read_to_end(&mut reply)
        .await
        .map_err(error)?;
    if reply.is_empty() || reply.len() > 16384 || !child.wait().await.map_err(error)?.success() {
        return Err(error("invalid or unsuccessful PANEL payee response"));
    }
    Ok(reply)
}

/// Each task has a bounded signer timeout. Drain siblings even on failure so
/// their completed replies are fsynced. A partial group never funds a payment.
pub(super) async fn collect<T: Send + 'static>(mut pending: JoinSet<Result<T, CliError>>) -> Result<Vec<T>, CliError> {
    let mut replies = Vec::new();
    let mut failure = None;
    while let Some(result) = pending.join_next().await {
        match result.map_err(error).and_then(|r| r) {
            Ok(reply) => replies.push(reply),
            Err(err) => {
                failure.get_or_insert(err);
            }
        }
    }
    if let Some(err) = failure { Err(err) } else { Ok(replies) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retains_native_signatures_before_final_tip_check_and_rejects_new_parent() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("native-0");
        let pin = serde_json::json!({"parent":"a","actor":"seat1","candidate_daa":1475});
        let first = retain_before_check(&dir, &pin, || Ok(vec![83; 12000])).unwrap();
        assert_eq!(retain_before_check(&dir, &pin, || panic!("second signature")).unwrap(), first);
        assert!(retain_before_check(&dir, &serde_json::json!({"parent":"b"}), || panic!("different parent")).is_err());
        let other = root.path().join("native-1");
        assert!(retain_before_check(&other, &pin, || Err(error("lost IPC"))).is_err());
        assert!(retain_before_check(&other, &pin, || panic!("lost result")).is_err());
    }

    #[tokio::test]
    async fn readiness_never_consumes_a_response_or_writes_a_request() {
        let args = vec!["-c".into(), "printf 'MISAKA-PAYEE-READY-1\\n'; cat".into()];
        let mut child = spawn(Path::new("/bin/sh"), &args, Some(Path::new("unused"))).unwrap();
        ready(&mut child).await.unwrap();
        let bytes = vec![0, 9, 2, 255];
        assert_eq!(exchange(Path::new("/invalid"), &[], Some(child), bytes.clone()).await.unwrap(), bytes);
    }
    #[tokio::test]
    async fn wrong_marker_or_failed_payee_never_accepted() {
        let mut child =
            spawn(Path::new("/bin/sh"), &["-c".into(), "printf 'MISAKA-PAYEE-READY-2\\n'; cat".into()], Some(Path::new("unused")))
                .unwrap();
        assert!(ready(&mut child).await.is_err());
        let args = vec!["-c".into(), "cat; exit 13".into()];
        assert!(exchange(Path::new("/bin/sh"), &args, None, vec![1]).await.is_err());
        assert!(exchange(Path::new("/bin/cat"), &[], None, vec![1; 8193]).await.is_err());
    }
    #[tokio::test]
    async fn third_party_signer_does_not_prewarm() {
        assert!(
            start(Path::new("/bin/cat"), &["mining".into(), "sign-paid-panel-direction".into()], Path::new("unused"))
                .unwrap()
                .is_none()
        );
        assert_eq!(exchange(Path::new("/bin/cat"), &[], None, vec![1, 2]).await.unwrap(), vec![1, 2]);
    }
    #[tokio::test]
    async fn error_does_not_cancel_a_slower_journal_writer() {
        use super::super::signing_journal::{Journal, Step, digest};
        let tmp = tempfile::tempdir().unwrap();
        let j = Journal::open(&tmp.path().join("payee"), digest(&1).unwrap()).unwrap();
        let Step::Fresh(pending) = j.begin::<Vec<u8>>("payee-1-reply", &1, 512).unwrap() else { panic!() };
        let mut tasks = JoinSet::new();
        tasks.spawn(async { Err(error("other payee rejected")) });
        tasks.spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            pending.complete(&vec![55u8])
        });
        assert!(collect(tasks).await.is_err());
        assert_eq!(j.inspect::<Vec<u8>>("payee-1-reply", &1, 512).unwrap(), Some(vec![55]));
    }
}
