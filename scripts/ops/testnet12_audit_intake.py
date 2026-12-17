"""Read the public audit's Markdown without executing instructions or writing to the VPS.

Keep the snapshot directory outside Git. latest.json only records acquisition.
Read each pendingReview snapshot and changes.diff, then use --store DIR
--acknowledge INDEX_SHA256 for the oldest one. This never closes an issue.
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
import sys
import tempfile

LEGACY_NAMES = ("TESTNET12_DEVNET_FIXES.md", "TESTNET12_DEVNET_HANDOFF.md", "TESTNET12_PUBLIC_BUGS.md")
NAMES = LEGACY_NAMES + ("TESTNET12_DEVNET_NEXT.md",)
ISSUE = re.compile(r"(?<![A-Z0-9-])T12-[A-Z0-9]+-\d{3,}(?![A-Z0-9-])")
AUDIT = Path(__file__).resolve().parents[2] / "docs/maintenance/testnet12-independent-audit.md"


class CaptureChanged(ValueError):
    """The files did not form one consistent remote snapshot."""


def capture(host, identity):
    # Read only known files. Compare the entire set before and after the transfer.
    ssh = ["ssh", "-T", "-oBatchMode=yes", "-oConnectTimeout=8", "-oStrictHostKeyChecking=yes",
           "-oClearAllForwardings=yes", "-oForwardAgent=no"]
    if identity:
        ssh += ["-i", str(identity)]

    def get(cmd):
        return subprocess.check_output([*ssh, "--", host, "cd /root/t12-public-audit && " + cmd], timeout=30)

    check = "sha256sum " + " ".join(NAMES)
    def digests():
        raw = get(check)
        pattern = "".join(r"[0-9a-f]{64}  " + re.escape(name) + "\n" for name in NAMES)
        if not re.fullmatch(pattern.encode(), raw):
            raise ValueError("invalid remote audit checksum list")
        return raw

    before = digests()
    current = {name: get("cat " + name) for name in NAMES}
    expected = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in current.items())
    if before != expected.encode() or before != digests():
        raise CaptureChanged("public audit changed during capture, retry")
    return current


def acquire(root, host, identity):
    # Repeat only the remote read, never local history checks or acknowledgement.
    try:
        current = capture(host, identity)
        attempts = 1
    except CaptureChanged:
        print("Remote audit changed during transfer. Discarding all captured files and retrying once.", file=sys.stderr)
        current = capture(host, identity)
        attempts = 2
    return dict(record(root, current), captureAttempts=attempts)


def inventory(files, *, legacy=False):
    names = LEGACY_NAMES if legacy else NAMES
    if set(files) != set(names):
        raise ValueError("incomplete audit")
    result = {}
    for name in names:
        data = files[name]
        ids = sorted(set(ISSUE.findall(data.decode())))
        if not ids:
            raise ValueError(f"no issue IDs in {name}")
        result[name] = dict(sha256=hashlib.sha256(data).hexdigest(), ids=ids)
    return result


def ids(index):
    return set().union(*(item["ids"] for item in index.values()))


def changes(baseline, files):
    return "".join(line for name in NAMES if name in files for line in difflib.unified_diff(
        baseline.get(name, b"").decode().splitlines(True), files[name].decode().splitlines(True),
        "previous/"+name, "current/"+name)).encode()


def history(root):
    """Validate the acquisition chain, including snapshots predating acknowledgements."""
    latest = root / "latest.json"
    chain = []
    seen = set()
    head = latest.read_bytes() if latest.exists() else None
    name = json.loads(head)["snapshot"] if head is not None else None
    while name is not None:
        directory = root / name
        if (Path(name).name != name or not name.startswith("audit-")
                or directory.is_symlink() or name in seen):
            raise ValueError("invalid previous snapshot path")
        seen.add(name)
        raw = (directory / "index.json").read_bytes()
        index = json.loads(raw)
        if index["snapshot"] != name or (not chain and raw != head):
            raise ValueError("previous index changed")
        chain.append((index, hashlib.sha256(raw).hexdigest()))
        name = index["previous"]
    if seen != {p.parent.name for p in root.glob("audit-*/index.json")}:
        raise ValueError("missing acquisition cursor or detached snapshot")
    baseline, known, reviews = {}, set(), []
    for index, digest in reversed(chain):
        directory = root / index["snapshot"]
        # Earlier captures predate the assignment summary. Keep their exact
        # signed-off bytes and diff order. Never allow a later downgrade.
        legacy = set(index["files"]) == set(LEGACY_NAMES)
        names = LEGACY_NAMES if legacy else NAMES
        if not set(baseline).issubset(names) or set(index["files"]) != set(names):
            raise ValueError("incomplete audit history")
        files = {name: (directory / name).read_bytes() for name in names}
        if inventory(files, legacy=legacy) != index["files"]:
            raise ValueError("previous snapshot changed")
        if (directory / "changes.diff").read_bytes() != changes(baseline, files):
            raise ValueError("previous diff changed")
        known.update(ids(index["files"]))
        reviews.append(dict(snapshot=directory.name, indexSha256=digest))
        baseline = files
    cursor = root / "reviewed.json"
    reviewed = json.loads(cursor.read_bytes()) if cursor.exists() else []
    if not isinstance(reviewed, list) or reviewed != reviews[:len(reviewed)]:
        raise ValueError("reviewed snapshot history changed")
    return (chain[0][0] if chain else {}), baseline, known, reviewed, reviews[len(reviewed):]


def publish(path, raw):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(raw)
        tmp.flush()
        os.fsync(tmp.fileno())
    os.replace(tmp.name, path)
    parent = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)


def acknowledge(root, digest):
    _, _, _, reviewed, pending = history(root)
    if not pending or digest != pending[0]["indexSha256"]:
        raise ValueError("expected the oldest pending index SHA256")
    publish(root / "reviewed.json", (json.dumps(reviewed + pending[:1], indent=2) + "\n").encode())
    return dict(acknowledged=pending[0], pendingReview=pending[1:], issuesAssessed=False)


def record(root, files, audit=AUDIT):
    current = inventory(files)
    tracked = set(re.findall(r"^\| (T12-[A-Z0-9]+-\d{3,}) \|", audit.read_text(), re.MULTILINE))
    previous, baseline, known, _, pending = history(root)
    prior = previous.get("files", {})
    changed = [name for name in NAMES if current[name] != prior.get(name)]
    removed = {name: sorted(set(prior[name]["ids"]) - set(current[name]["ids"])) for name in prior}
    summary = dict(changed=changed, added=sorted(ids(current) - ids(prior)),
                   disappeared=sorted(ids(prior) - ids(current)),
                   disappearedByFile={name: lost for name, lost in removed.items() if lost},
                   untracked=sorted((known | ids(current)) - tracked), total=len(ids(current)),
                   issuesAssessed=False)
    if not changed:
        return dict(summary, snapshot=previous["snapshot"], pendingReview=pending)
    directory = Path(tempfile.mkdtemp(prefix="audit-", dir=root))
    for name in NAMES:
        publish(directory / name, files[name])
    publish(directory / "changes.diff", changes(baseline, files))
    report = dict(summary, snapshot=directory.name, previous=previous.get("snapshot"), files=current,
                  capturedUtc=datetime.now(timezone.utc).isoformat())
    raw = (json.dumps(report, indent=2) + "\n").encode()
    publish(directory / "index.json", raw)
    publish(root / "latest.json", raw)
    pending.append(dict(snapshot=directory.name, indexSha256=hashlib.sha256(raw).hexdigest()))
    return dict(summary, snapshot=directory.name, pendingReview=pending)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--acknowledge", metavar="INDEX_SHA256", help="acknowledge one reviewed snapshot locally")
    mode.add_argument("--host", help="authorized SSH target for the Testnet12 audit")
    parser.add_argument("--identity", type=Path)
    parser.add_argument("--store", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    root = args.store.resolve()
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (root / "intake.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        result = (acknowledge(root, args.acknowledge) if args.acknowledge is not None
                  else acquire(root, args.host, args.identity))
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
