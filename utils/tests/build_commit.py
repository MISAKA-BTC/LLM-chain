"""Exercise build metadata via a tiny Cargo probe or an existing build script."""
import argparse
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile

UTILS = Path(__file__).resolve().parents[1]
NO_HASH = "RUSTY_KASPA_NO_COMMIT_HASH"
EXPECTED = "RUSTY_KASPA_EXPECTED_COMMIT"


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()


def probe(repo, env, *, failure=False):
    executable = env.get("COMMIT_PROBE_BUILD_SCRIPT")
    command = [executable] if executable else ["cargo", "run", "--offline", "--quiet"]
    run = subprocess.run(command, cwd=repo / "utils",
                         env={**env, "CARGO_MANIFEST_DIR": str(repo / "utils")}, capture_output=True, text=True)
    if failure:
        assert run.returncode and "expected Git commit" in run.stderr, run.stderr
        return
    assert run.returncode == 0, run.stderr
    if executable:
        directives = [s.split("=", 1)[1] for s in run.stdout.splitlines() if s.startswith("cargo:rustc-env=")]
        emitted = dict(s.split("=", 1) for s in directives)
        return [emitted["RUSTY_KASPA_GIT_FULL_COMMIT_HASH"], emitted["RUSTY_KASPA_GIT_SHORT_COMMIT_HASH"]]
    return run.stdout.splitlines()


def verify(label, repo, env):
    expected = [git(repo, "rev-parse", "HEAD"), git(repo, "rev-parse", "--short", "HEAD")]
    assert len(expected[0]) == 40 and probe(repo, env) == expected, label
    print(f"{label}: {expected[0]}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-script", type=Path, help="run an existing utils build script directly, without Cargo")
    parser.add_argument("--source", type=Path, help="preflight an actual release checkout using --build-script, without Cargo")
    parser.add_argument("--expected-commit", help="independently fixed full release commit for --source")
    args = parser.parse_args()
    build_script = args.build_script
    if args.source is not None or args.expected_commit is not None:
        if not (args.source and build_script and re.fullmatch(r"[0-9a-f]{40}", args.expected_commit or "")):
            parser.error("checkout preflight requires --source, --build-script and a full --expected-commit")
        repo = args.source.resolve(strict=True)
        head = git(repo, "rev-parse", "--verify", "HEAD^{commit}")
        if head != args.expected_commit or Path(git(repo, "rev-parse", "--show-toplevel")).resolve() != repo:
            parser.error("source root or HEAD differs from the fixed release checkout")
        if git(repo, "status", "--porcelain", "--untracked-files=normal"):
            parser.error("release checkout contains changes")
        env = dict(os.environ, COMMIT_PROBE_BUILD_SCRIPT=str(build_script.resolve(strict=True)), **{EXPECTED: head})
        expected = [head, git(repo, "rev-parse", "--short", head)]
        if probe(repo, env) != expected:
            parser.error("build script emitted different release metadata")
        print(f"Release checkout metadata: {head} ({expected[1]})")
        return
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        repo = root / "primary"
        project = repo / "utils"
        (project / "src").mkdir(parents=True)
        git(repo, "init", "-q", "-b", "main")
        git(repo, "config", "user.name", "fixture")
        git(repo, "config", "user.email", "fixture@example.invalid")
        git(repo, "config", "commit.gpgsign", "false")
        shutil.copyfile(UTILS / "build.rs", project / "build.rs")
        if build_script is None:
            import tomllib
            version = tomllib.loads((UTILS / "Cargo.toml").read_text())["build-dependencies"]["duct"]
            (project / "Cargo.toml").write_text('[package]\nname="commit-probe"\nversion="0.0.0"\nedition="2024"\n'
                                                f'[build-dependencies]\nduct="{version}"\n')
            (project / "src/main.rs").write_text('fn main(){println!("{}\\n{}", env!("RUSTY_KASPA_GIT_FULL_COMMIT_HASH"),'
                                                 'env!("RUSTY_KASPA_GIT_SHORT_COMMIT_HASH"));}')
        git(repo, "add", "utils")
        git(repo, "commit", "-qm", "first")
        first = git(repo, "rev-parse", "HEAD")
        env = os.environ.copy()
        for key in (EXPECTED, NO_HASH, "COMMIT_PROBE_BUILD_SCRIPT"):
            env.pop(key, None)
        if build_script is not None:
            env["COMMIT_PROBE_BUILD_SCRIPT"] = str(build_script.resolve(strict=True))
        env["CARGO_TARGET_DIR"] = str(root / "target")
        verify("branch", repo, env)
        git(repo, "commit", "--allow-empty", "-qm", "second")
        verify("advanced branch", repo, env)
        git(repo, "checkout", "-q", "--detach", first)
        verify("detached HEAD", repo, env)
        linked = root / "linked"
        git(repo, "worktree", "add", "-q", str(linked), "main")
        verify("linked worktree", linked, env)
        git(linked, "pack-refs", "--all", "--prune")
        assert not (repo / ".git/refs/heads/main").exists()
        verify("packed ref in linked worktree", linked, env)
        git(repo, "switch", "-qc", "standalone-packed")
        git(repo, "pack-refs", "--all", "--prune")
        assert not (repo / ".git/refs/heads/standalone-packed").exists()
        verify("packed ref in standalone checkout", repo, env)
        git(linked, "commit", "--allow-empty", "-qm", "third")
        verify("updated packed branch", linked, env)
        head = git(linked, "rev-parse", "HEAD")
        verify("release preflight", linked, {**env, EXPECTED: head})
        probe(linked, {**env, EXPECTED: first}, failure=True)
        probe(linked, {**env, NO_HASH: "1", EXPECTED: head}, failure=True)
        assert probe(linked, {**env, NO_HASH: "1"}) == ["", ""]
        print("Mismatch and disabled embedding rejected when a commit is required.")


if __name__ == "__main__":
    main()
