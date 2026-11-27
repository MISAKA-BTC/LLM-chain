//! Supervision of the verifier's locally configured QF1 process.
use super::LocalOriginalBody;
use std::{
    io::{self, Read},
    os::{fd::{AsRawFd, OwnedFd}, unix::{net::UnixStream, process::CommandExt}},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// The verifier owns the executable, artifact location and physical policy.
pub struct Qf1WorkerPaths<'a> {
    pub executable: &'a Path,
    pub model: &'a Path,
    pub runtime_config: &'a Path,
}

pub(super) fn replay_body(mut command: Command, deadline: Instant) -> io::Result<LocalOriginalBody> {
    const MAX_BODY: usize = 4096;
    let remaining = || {
        deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
    };
    let (mut reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    command.arg("--worker-original-body").arg("--job-timeout-ms").arg(remaining()?.as_millis().to_string());
    let mut child = command.process_group(0).stdin(Stdio::null()).stdout(Stdio::from(OwnedFd::from(writer))).spawn()?;
    drop(command); // Only the child should keep the write end open.
    let mut reaped = false;
    let result = (|| {
        let mut bytes = Vec::new();
        let mut buf = [0; 1024];
        loop {
            let timeout = remaining()?.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
            let mut fd = libc::pollfd { fd: reader.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: the reader owns this descriptor and poll receives one entry.
            let ready = unsafe { libc::poll(&mut fd, 1, timeout) };
            if ready == 0 { continue; }
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted { continue; }
                return Err(error);
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if n <= MAX_BODY - bytes.len() => bytes.extend_from_slice(&buf[..n]),
                Ok(_) => return Err(io::Error::other("QF1 worker exceeded the Original body size limit")),
                Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => continue,
                Err(e) => return Err(e),
            }
        }
        loop {
            let left = remaining()?;
            if let Some(status) = child.try_wait()? {
                reaped = true;
                if !status.success() {
                    return Err(io::Error::other(format!("QF1 replay worker exited with {status}")));
                }
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    })();
    if result.is_err() && !reaped {
        // The unreaped leader reserves this process-group ID. Cancel GPU helpers
        // that inherited the group before waiting for the leader.
        if let Ok(group) = libc::pid_t::try_from(child.id()) {
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;

    #[test]
    fn process_exit_deadline_and_complete_body_are_required() {
        let body = LocalOriginalBody {
            counts: [1, 1, 1, 5], roots: [kaspa_consensus_core::Hash64::default(); 4], ticket: [3; 32],
        };
        let run = |script: &str, budget| {
            let mut child = Command::new("/bin/sh");
            child.args(["-c", script, "worker"]).env("BODY", serde_json::to_string(&body).unwrap());
            replay_body(child, Instant::now() + budget)
        };
        let budget = Duration::from_secs(5);
        assert_eq!(run("printf '%s' \"$BODY\"", budget).unwrap(), body);
        assert!(run("printf '%s' \"$BODY\"; exit 2", budget).is_err());
        assert!(run("printf '{'", budget).is_err());
        assert!(run("printf '%5000s' ''", budget).is_err());
        assert_eq!(run("exec sleep 5", Duration::from_millis(30)).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn rejected_response_releases_descendant_handles() {
        let (mut probe, inherited) = UnixStream::pair().unwrap();
        probe.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 5 & printf '%5000s' ''; wait", "worker"])
            .stderr(Stdio::from(OwnedFd::from(inherited)));
        let err = replay_body(command, Instant::now() + Duration::from_secs(5)).unwrap_err();
        assert!(err.to_string().contains("size limit"));
        assert_eq!(probe.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    #[ignore = "requires MISAKA_PRIVATE_QF1_FULL and a built Metal palw-qf1-runtime"]
    fn supervised_worker_replays_reference_original() {
        use std::path::PathBuf;
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let evidence = std::fs::read(repo.join("docs/evidence/palw/pgm1-qf1-runtime/external-trace-context.json")).unwrap();
        let fixture: serde_json::Value = serde_json::from_slice(&evidence).unwrap();
        let bound = &fixture["installed_binary_handoff"]["bound_worker"];
        let identity = &bound["registered_fields"];
        let body: LocalOriginalBody = serde_json::from_value(bound["compact_response"].clone()).unwrap();
        let mut input = tempfile::NamedTempFile::new().unwrap();
        serde_json::to_writer(input.as_file_mut(), &fixture["input_ids"]).unwrap();
        let binary = std::env::var_os("PGM1_RUNTIME_BIN").map(PathBuf::from)
            .unwrap_or_else(|| repo.join("target/debug/palw-qf1-runtime"));
        let mut command = Command::new(binary);
        command.arg("trace").arg(std::env::var_os("MISAKA_PRIVATE_QF1_FULL").unwrap()).arg(input.path())
            .args(["1", "32000000", "--runtime-config"]).arg(repo.join("docs/design/palw/tir/examples/pgm1-runtime.toml"))
            .arg("--trace-context");
        for key in ["job", "attempt", "context_digest"] {
            command.arg(fixture[key].as_str().unwrap());
        }
        command.arg("--fixed-target").arg(format!("01{}", "00".repeat(32))).arg("--exec-binding");
        for field in ["local_descriptor", "artifact_root", "class", "tokenizer"] {
            command.arg(identity[field].as_str().unwrap());
        }
        command.arg(body.roots[0].to_string()).arg("--verify-original").arg(body.counts[1].to_string())
            .arg(faster_hex::hex_string(&body.ticket)).arg("--verify-trace-count").arg(body.counts[3].to_string());
        assert_eq!(replay_body(command, Instant::now() + Duration::from_secs(300)).unwrap(), body);
    }

}
