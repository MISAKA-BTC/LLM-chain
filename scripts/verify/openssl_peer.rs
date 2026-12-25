//! Test-only exchange with the independent OpenSSL implementation.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub fn exchange(suite: &str, request: &[u8]) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .take(4)
        .map(|dir| dir.join("scripts/verify/pq_openssl_peer.py"))
        .find(|path| path.is_file())
        .expect("repository OpenSSL peer");
    let mut child = Command::new("python3")
        .arg("-B")
        .arg(path)
        .arg(suite)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start OpenSSL test peer");
    child.stdin.take().unwrap().write_all(request).unwrap();
    let reply = child.wait_with_output().unwrap();
    assert!(reply.status.success(), "OpenSSL rejected {suite}");
    reply.stdout
}
