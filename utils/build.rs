use duct::cmd;
use std::{env, fs, path::Path};

fn git(root: &Path, args: &[&str]) -> Option<String> {
    cmd("git", args).dir(root).read().ok()
}

fn watch(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
}

fn valid_commit(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn commit(root: &Path) -> Option<(String, String)> {
    let dot_git = root.join(".git");
    if !dot_git.exists() {
        return None; // A source archive might be extracted inside an unrelated repository.
    }
    if dot_git.is_file() {
        watch(&dot_git);
    }
    let head = git(root, &["rev-parse", "--git-path", "HEAD"]).map_or_else(|| dot_git.join("HEAD"), |p| root.join(p));
    watch(&head);

    // Preserve loose-ref builds from a standalone checkout without the Git executable.
    let head_text = fs::read_to_string(&head).ok();
    let mut fallback = head_text.as_deref().map(str::trim).map(str::to_owned);
    if let Some(name) = head_text.as_deref().and_then(|s| s.trim().strip_prefix("ref: ")) {
        let loose = git(root, &["rev-parse", "--git-path", name]).map_or_else(|| dot_git.join(name), |p| root.join(p));
        // Updating a packed branch creates a loose ref without touching packed-refs.
        // Watching an existing ancestor catches that creation without perpetual rebuilds.
        if let Some(existing) = loose.ancestors().find(|p| p.exists()) {
            watch(existing);
        }
        if let Some(path) = git(root, &["rev-parse", "--git-path", "packed-refs"]) {
            let packed = root.join(path);
            if packed.is_file() {
                watch(&packed);
            }
        }
        fallback = fs::read_to_string(loose).ok().map(|s| s.trim().to_owned());
    }
    let full = git(root, &["rev-parse", "--verify", "HEAD^{commit}"]).or(fallback).filter(|s| valid_commit(s))?;
    let short = git(root, &["rev-parse", "--short", &full]).unwrap_or_else(|| full[..7].to_owned());
    Some((full, short))
}

fn main() {
    // The node-only runner validates this script in its normal mode first.
    // In its Cargo child, only kaspad/build.rs tracks HEAD and the release pin.
    println!("cargo::rerun-if-env-changed=MISAKA_T12_NODE_ONLY");
    println!("cargo::rerun-if-env-changed=MISAKA_T13_RELEASE_PAIR");
    let pair = env::var_os("MISAKA_T13_RELEASE_PAIR");
    let single = env::var_os("MISAKA_T12_NODE_ONLY");
    assert!(pair.is_none() || single.is_none(), "ambiguous release revision mode");
    if let Some(mode) = single.or(pair) {
        assert_eq!(mode, "1");
        println!("cargo::rerun-if-env-changed=RUSTY_KASPA_NO_COMMIT_HASH");
        assert!(env::var_os("RUSTY_KASPA_NO_COMMIT_HASH").is_none(), "disabled node revision");
        assert!(env::var("RUSTY_KASPA_EXPECTED_COMMIT").is_ok_and(|s| valid_commit(&s)), "expected Git commit required");
        println!("cargo::rerun-if-changed=build.rs");
        println!("cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH=");
        println!("cargo:rustc-env=RUSTY_KASPA_GIT_SHORT_COMMIT_HASH=");
        return;
    }
    println!("cargo::rerun-if-env-changed=RUSTY_KASPA_NO_COMMIT_HASH");
    println!("cargo::rerun-if-env-changed=RUSTY_KASPA_EXPECTED_COMMIT");
    let manifest = env::var_os("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest).parent().unwrap();
    let (full, short) = if env::var_os("RUSTY_KASPA_NO_COMMIT_HASH").is_some() { None } else { commit(root) }.unwrap_or_default();
    if let Some(expected) = env::var_os("RUSTY_KASPA_EXPECTED_COMMIT") {
        assert!(
            valid_commit(&full) && expected.to_str() == Some(full.as_str()),
            "expected Git commit {expected:?}, resolved {full:?}"
        );
    }
    println!("cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH={full}");
    println!("cargo:rustc-env=RUSTY_KASPA_GIT_SHORT_COMMIT_HASH={short}");
}
