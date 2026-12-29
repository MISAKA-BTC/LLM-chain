"""Exercise the production build scripts with a minimal offline Cargo graph."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
MODE = "MISAKA_T13_RELEASE_PAIR"
PIN = "RUSTY_KASPA_EXPECTED_COMMIT"


def exercise(root):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "MISAKA_", "RUSTY_KASPA_"))}
    env.update(CARGO_TARGET_DIR=str(root / "target"), CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    cargo = ["cargo", "build", "--offline", "--message-format=json", "--bins", "--workspace"]

    def git(*args):
        return subprocess.check_output(["git", "-c", "user.name=fixture", "-c", "user.email=f@example.invalid", *args],
                                       cwd=root, env=env, text=True).strip()

    def write(name, body):
        p = root / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(body + "\n")

    git("init", "-q")
    write(".gitignore", "/target\n/Cargo.lock")
    write("Cargo.toml", '[workspace]\nresolver="2"\nmembers=["utils","core","kaspad","misaka/apps/cli"]')
    for folder, package, depends in [
        ("utils", "kaspa-utils", '[build-dependencies]\nduct="0.13.7"'),
        ("core", "kaspa-consensus-core", '[dependencies]\nkaspa-utils={path="../utils"}'),
        ("kaspad", "kaspad", '[dependencies]\nkaspa-consensus-core={path="../core"}'),
        ("misaka/apps/cli", "misaka-cli", '[dependencies]\nkaspa-consensus-core={path="../../../core"}'),
    ]:
        write(folder + "/Cargo.toml", f'[package]\nname="{package}"\nversion="1.0.0"\nedition="2021"\n{depends}')
        if folder != "core":
            shutil.copyfile(ROOT / folder / "build.rs", root / folder / "build.rs")
        if folder in ("kaspad", "misaka/apps/cli"):
            write(folder + "/src/main.rs", 'fn main(){println!("{} {}", env!("MISAKA_NODE_FULL"), kaspa_consensus_core::RULE)}')
    write("utils/src/lib.rs", 'pub const REV: &str = env!("RUSTY_KASPA_GIT_FULL_COMMIT_HASH");')
    write("core/src/lib.rs", 'pub const RULE: u8 = 1;')
    git("add", ".")
    git("commit", "-qm", "fixture")

    def build(case, rule, core_fresh):
        head = git("rev-parse", "HEAD")
        start = time.monotonic()
        raw = subprocess.check_output(cargo, cwd=root, env={**env, MODE: "1", PIN: head})
        artifacts = {x["target"]["name"]: x["fresh"] for x in map(json.loads, raw.splitlines())
                     if x["reason"] == "compiler-artifact" and x["target"]["name"] in
                     {"kaspa_utils", "kaspa_consensus_core", "kaspad", "misaka-cli"}}
        assert artifacts == dict(kaspa_utils=case != "baseline", kaspa_consensus_core=core_fresh,
                                 kaspad=case == "unchanged", **{"misaka-cli": case == "unchanged"}), artifacts
        binaries = {}
        for name in ("kaspad", "misaka-cli"):
            p = root / "target/debug" / name
            assert subprocess.check_output([p], text=True).strip() == f"{head} {rule}"
            binaries[name] = hashlib.sha256(p.read_bytes()).hexdigest()
        print(json.dumps(dict(case=case, fresh=artifacts, sha256=binaries, seconds=time.monotonic()-start)))
        return binaries

    first = build("baseline", 1, False)
    assert build("unchanged", 1, True) == first
    git("commit", "-qm", "revision", "--allow-empty")
    second = build("revision", 1, True)
    assert all(second[k] != first[k] for k in first)
    write("core/src/lib.rs", 'pub const RULE: u8 = 2;')
    git("commit", "-qam", "rule")
    build("rules", 2, False)
    bad = subprocess.run(cargo, cwd=root, env={**env, MODE: "1", PIN: "0"*40}, capture_output=True)
    assert bad.returncode and b"expected Git commit differs" in bad.stdout + bad.stderr


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with tempfile.TemporaryDirectory(prefix="release-pair-") as tmp:
        exercise(Path(tmp))
