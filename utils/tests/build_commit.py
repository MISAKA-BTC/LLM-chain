"""Run with python3 utils/tests/build_commit.py. Builds only a tiny metadata probe."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

UTILS = Path(__file__).resolve().parents[1]
NO_HASH = "RUSTY_KASPA_NO_COMMIT_HASH"
EXPECTED = "RUSTY_KASPA_EXPECTED_COMMIT"


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()


def probe(repo, env, *, failure=False):
    run = subprocess.run(["cargo", "run", "--offline", "--quiet"], cwd=repo / "utils",
                         env=env, capture_output=True, text=True)
    if failure:
        assert run.returncode and "expected Git commit" in run.stderr, run.stderr
        return
    assert run.returncode == 0, run.stderr
    return run.stdout.splitlines()


def verify(label, repo, env):
    expected = [git(repo, "rev-parse", "HEAD"), git(repo, "rev-parse", "--short", "HEAD")]
    assert len(expected[0]) == 40 and probe(repo, env) == expected, label
    print(f"{label}: {expected[0]}")


def main():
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
        version = tomllib.loads((UTILS / "Cargo.toml").read_text())["build-dependencies"]["duct"]
        (project / "Cargo.toml").write_text('[package]\nname="commit-probe"\nversion="0.0.0"\nedition="2024"\n'
                                            f'[build-dependencies]\nduct="{version}"\n')
        (project / "src/main.rs").write_text('fn main(){println!("{}\\n{}", env!("RUSTY_KASPA_GIT_FULL_COMMIT_HASH"),'
                                             'env!("RUSTY_KASPA_GIT_SHORT_COMMIT_HASH"));}')
        git(repo, "add", "utils")
        git(repo, "commit", "-qm", "first")
        first = git(repo, "rev-parse", "HEAD")
        env = os.environ.copy()
        for key in (EXPECTED, NO_HASH):
            env.pop(key, None)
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
