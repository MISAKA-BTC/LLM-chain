//! No trial profile, no connection. Both subcommands fail before any key access.
#![cfg(all(unix, feature = "paid-devnet"))]
use std::{io::ErrorKind, net::TcpListener, process::Command};

#[test]
fn isolated_commands_refuse_before_connecting() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let owner = "1".repeat(128);
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_misaka"))
            .env("HOME", home.path())
            .current_dir(home.path())
            .args(["--network", "devnet-1", "--rpc", &address, "wallet", "native-pq"])
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        String::from_utf8(output.stderr).unwrap()
    };
    for args in [
        vec!["status", "--owner", &owner],
        vec![
            "account",
            "--owner",
            &owner,
            "--operation",
            "rotate",
            "--payload",
            "missing",
            "--funding",
            "missing",
            "--out",
            "unused",
            "--resume",
            "--submit",
        ],
    ] {
        let err = run(&args);
        assert!(err.contains("expected isolated native PQ trial"), "{err}");
    }
    assert!(run(&["account", "--owner", &owner, "--operation", "register"]).contains("--payload"));
    assert!(run(&["call"]).contains("unrecognized subcommand"));
}
