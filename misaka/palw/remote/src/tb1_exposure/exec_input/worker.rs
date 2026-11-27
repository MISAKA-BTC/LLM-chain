//! Supervision of the verifier's locally configured QF1 process.
use super::LocalOriginalBody;
use std::{
    io::{self, Read, Seek, SeekFrom},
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

pub(super) fn replay_body(command: &mut Command, deadline: Instant) -> io::Result<LocalOriginalBody> {
    // A fixed-size result is independent of context length. A temporary file
    // lets the parent enforce its own deadline even if the child stops reading.
    const MAX_BODY: u64 = 4096;
    let mut output = tempfile::tempfile()?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut child = command.arg("--worker-original-body")
        .arg("--job-timeout-ms").arg(remaining.as_millis().to_string())
        .stdin(Stdio::null()).stdout(output.try_clone()?).spawn()?;
    let result = (|| {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if output.metadata()?.len() > MAX_BODY {
                return Err(io::Error::other("QF1 worker exceeded the Original body size limit"));
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(io::Error::other(format!("QF1 replay worker exited with {status}")));
                }
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
        }
        output.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        output.take(MAX_BODY + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BODY {
            return Err(io::Error::other("oversized QF1 worker result"));
        }
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    })();
    if result.is_err() {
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
            replay_body(&mut child, Instant::now() + budget)
        };
        let budget = Duration::from_secs(5);
        assert_eq!(run("printf '%s' \"$BODY\"", budget).unwrap(), body);
        assert!(run("printf '%s' \"$BODY\"; exit 2", budget).is_err());
        assert!(run("printf '{'", budget).is_err());
        assert!(run("printf '%5000s' ''", budget).is_err());
        assert_eq!(run("exec sleep 5", Duration::from_millis(30)).unwrap_err().kind(), io::ErrorKind::TimedOut);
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
        assert_eq!(replay_body(&mut command, Instant::now() + Duration::from_secs(300)).unwrap(), body);
    }

}
