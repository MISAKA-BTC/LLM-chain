"""Read the public audit's Markdown without executing instructions or writing to the VPS.

Keep the snapshot directory outside Git. Review changes.diff even when the ID set is unchanged.
"""
import argparse
from datetime import datetime, timezone
import difflib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

NAMES = ("TESTNET12_DEVNET_FIXES.md", "TESTNET12_DEVNET_HANDOFF.md", "TESTNET12_PUBLIC_BUGS.md")
ISSUE = re.compile(r"(?<![A-Z0-9-])T12-[A-Z0-9]+-\d{3,}(?![A-Z0-9-])")
AUDIT = Path(__file__).resolve().parents[2] / "docs/maintenance/testnet12-independent-audit.md"


def capture(host, identity):
    # Read only known files. Compare the entire set before and after the transfer.
    ssh = ["ssh", "-T", "-oBatchMode=yes", "-oConnectTimeout=8", "-oStrictHostKeyChecking=yes",
           "-oClearAllForwardings=yes", "-oForwardAgent=no"]
    if identity:
        ssh += ["-i", str(identity)]

    def get(cmd):
        return subprocess.check_output([*ssh, "--", host, "cd /root/t12-public-audit && " + cmd], timeout=30)

    check = "sha256sum " + " ".join(NAMES)
    before = get(check)
    current = {name: get("cat " + name) for name in NAMES}
    expected = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in current.items())
    if before != expected.encode() or before != get(check):
        raise ValueError("public audit changed during capture, retry")
    return current


def inventory(files):
    if set(files) != set(NAMES):
        raise ValueError("incomplete audit")
    result = {}
    for name in NAMES:
        data = files[name]
        ids = sorted(set(ISSUE.findall(data.decode())))
        if not ids:
            raise ValueError(f"no issue IDs in {name}")
        result[name] = dict(sha256=hashlib.sha256(data).hexdigest(), ids=ids)
    return result


def record(root, files, audit=AUDIT):
    current = inventory(files)
    tracked = set(re.findall(r"^\| (T12-[A-Z0-9]+-\d{3,}) \|", audit.read_text(), re.MULTILINE))
    def ids(index):
        return set().union(*(item["ids"] for item in index.values()))

    latest = root / "latest.json"
    previous, baseline = {}, {}
    if latest.exists():
        previous = json.loads(latest.read_bytes())
        prior = root / previous["snapshot"]
        if prior.parent != root or not prior.name.startswith("audit-") or prior.is_symlink():
            raise ValueError("invalid previous snapshot path")
        baseline = {name: (prior / name).read_bytes() for name in NAMES}
        if inventory(baseline) != previous["files"]:
            raise ValueError("previous snapshot changed")
    changed = [name for name in NAMES if current[name] != previous.get("files", {}).get(name)]
    summary = dict(changed=changed, added=sorted(ids(current) - ids(previous.get("files", {}))),
                   disappeared=sorted(ids(previous.get("files", {})) - ids(current)),
                   untracked=sorted(ids(current) - tracked), total=len(ids(current)))
    if not changed:
        return dict(summary, snapshot=previous["snapshot"])
    directory = Path(tempfile.mkdtemp(prefix="audit-", dir=root))
    with (directory / "changes.diff").open("x") as diff:
        for name, data in files.items():
            (directory / name).write_bytes(data)
            diff.writelines(difflib.unified_diff(baseline.get(name, b"").decode().splitlines(True),
                                                 data.decode().splitlines(True), "previous/"+name, "current/"+name))
    report = dict(summary, snapshot=directory.name, previous=previous.get("snapshot"), files=current,
                  capturedUtc=datetime.now(timezone.utc).isoformat())
    raw = json.dumps(report, indent=2) + "\n"
    (directory / "index.json").write_text(raw)
    with tempfile.NamedTemporaryFile(mode="w", dir=root, delete=False) as tmp:
        tmp.write(raw)
        tmp.flush()
        os.fsync(tmp.fileno())
    os.replace(tmp.name, latest)
    return dict(summary, snapshot=directory.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, help="authorized SSH target for the Testnet12 audit")
    parser.add_argument("--identity", type=Path)
    parser.add_argument("--store", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    root = args.store.resolve()
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (root / "intake.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        print(json.dumps(record(root, capture(args.host, args.identity)), indent=2))


if __name__ == "__main__":
    main()
