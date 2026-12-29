// Supervised node-only and T13 paired releases opt in. Other Cargo invocations keep
// their usual workspace metadata, including builds from source archives.
use std::{env, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git").args(args).current_dir(root).output().expect("git required for a pinned node");
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).expect("non-UTF-8 git output").trim_end().to_owned()
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=MISAKA_T12_NODE_ONLY");
    println!("cargo::rustc-check-cfg=cfg(node_revision)");
    println!("cargo::rerun-if-env-changed=MISAKA_T13_RELEASE_PAIR");
    let cli = env::var("CARGO_PKG_NAME").as_deref() == Ok("misaka-cli");
    if cli { println!("cargo::rerun-if-changed=../../../kaspad/build.rs"); }
    let pair = env::var_os("MISAKA_T13_RELEASE_PAIR");
    let single = env::var_os("MISAKA_T12_NODE_ONLY");
    assert!(pair.is_none() || single.is_none(), "ambiguous release revision mode");
    if cli && pair.is_none() { return; }
    let Some(mode) = pair.or(single) else { return };
    assert_eq!(mode, "1");
    println!("cargo::rerun-if-env-changed=RUSTY_KASPA_EXPECTED_COMMIT");
    println!("cargo::rerun-if-env-changed=RUSTY_KASPA_NO_COMMIT_HASH");
    assert!(env::var_os("RUSTY_KASPA_NO_COMMIT_HASH").is_none(), "disabled node revision");
    let manifest = env::var_os("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest).ancestors().nth(if cli { 3 } else { 1 }).unwrap();
    assert!(root.join(".git").exists(), "not a release checkout");
    assert_eq!(root.canonicalize().unwrap(), Path::new(&git(root, &["rev-parse", "--show-toplevel"])).canonicalize().unwrap());
    if root.join(".git").is_file() {
        println!("cargo::rerun-if-changed={}", root.join(".git").display());
    }
    let watch = |name: &str| {
        let path = root.join(git(root, &["rev-parse", "--git-path", name]));
        if let Some(p) = path.ancestors().find(|p| p.exists()) {
            println!("cargo::rerun-if-changed={}", p.display());
        }
        path
    };
    let head = watch("HEAD");
    if let Some(name) = std::fs::read_to_string(head).unwrap().trim().strip_prefix("ref: ") {
        watch(name);
        let packed = root.join(git(root, &["rev-parse", "--git-path", "packed-refs"]));
        if packed.is_file() {
            println!("cargo::rerun-if-changed={}", packed.display());
        }
    }
    let full = git(root, &["rev-parse", "--verify", "HEAD^{commit}"]);
    let short = git(root, &["rev-parse", "--short", &full]);
    assert!(full.len() == 40 && full.bytes().all(|b| b.is_ascii_hexdigit()) && !short.is_empty() && full.starts_with(&short));
    assert_eq!(env::var("RUSTY_KASPA_EXPECTED_COMMIT").as_deref(), Ok(full.as_str()), "expected Git commit differs from HEAD");
    // RPC carries the same prefix as whole bytes. Extend Git's unique
    // abbreviation by one nibble if needed, never truncate it.
    let short = &full[..short.len().next_multiple_of(2)];
    println!("cargo::rustc-cfg=node_revision");
    println!("cargo::rustc-env=MISAKA_NODE_FULL={full}");
    println!("cargo::rustc-env=MISAKA_NODE_SHORT={short}");
}
