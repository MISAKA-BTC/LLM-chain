"""Create or audit a session's mandatory Devnet matrix. Never starts a node."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

SOURCE = Path(__file__).resolve().parents[2] / "docs/devnet/verification-46.md"
IDS = [f"{group}{n:02d}" for group, size in zip("ABCD", (13, 15, 7, 11)) for n in range(1, size + 1)]
STATES = ("NOT_RUN", "BLOCKED", "PARTIAL", "FAIL", "PASS")
SCHEMA = "llmarket-devnet-verification-v1"


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def unique(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate JSON field")
    return obj


def text(value):
    return isinstance(value, str) and bool(value.strip())


def create(session):
    require(text(session), "empty session")
    rows = re.findall(r"^\| ([A-Z]\d\d) \| (.+) \|$", SOURCE.read_text(encoding="utf-8"), re.M)
    require([key for key, _ in rows] == IDS, "invalid verification catalog")
    return dict(schema=SCHEMA, session=session, profile="", cases=[
        dict(id=key, criterion=criterion, plan="", status="NOT_RUN", result="", next="", evidence=[])
        for key, criterion in rows])


def evidence_digest(root, name):
    require(text(name) and not Path(name).is_absolute() and ".." not in Path(name).parts, "unsafe evidence path")
    file = root / name
    require(file.resolve(strict=True).is_relative_to(root) and file.is_file() and file.stat().st_size > 0,
            "missing, empty or external evidence")
    digest = hashlib.sha256()
    with file.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def audit(path, *, ready=False, close=False):
    data = json.loads(path.read_bytes(), object_pairs_hook=unique)
    expected = create(data["session"])
    rows = data["cases"]
    require(data["schema"] == SCHEMA and [r["id"] for r in rows] == IDS, "missing, reordered or duplicate ID")
    groups = {key: [] for key in STATES}
    checked = {}
    for record, original in zip(rows, expected["cases"], strict=True):
        key, status = record["id"], record["status"]
        require(record["criterion"] == original["criterion"] and status in STATES, f"{key} criterion or status changed")
        groups[status].append(key)
        if ready or close or status != "NOT_RUN":
            require(text(data["profile"]) and text(record["plan"]), f"{key} profile or plan missing")
        if close or status != "NOT_RUN":
            require(text(record["result"]), f"{key} observation or reason missing")
        if status != "PASS" and (close or status != "NOT_RUN"):
            require(text(record["next"]), f"{key} resumption condition missing")
        evidence = record["evidence"]
        require(type(evidence) is list and (status not in ("PASS", "PARTIAL", "FAIL") or evidence), f"{key} evidence required")
        for item in evidence:
            name = item["path"]
            if name not in checked:
                checked[name] = evidence_digest(path.resolve().parent, name)
            require(checked[name] == item["sha256"], f"{key} evidence digest mismatch")
    return dict(session=data["session"], count=len(rows), groups=groups, allReportedPass=len(groups["PASS"]) == len(IDS))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    init = commands.add_parser("init")
    init.add_argument("path", type=Path)
    init.add_argument("--session", required=True)
    check = commands.add_parser("check")
    check.add_argument("path", type=Path)
    check.add_argument("--ready", action="store_true", help="require a profile and all 46 plans")
    check.add_argument("--close", action="store_true", help="require reasons and next steps for every unfinished case")
    check.add_argument("--complete", action="store_true", help="require all cases reported PASS with intact evidence")
    args = parser.parse_args()
    if args.action == "init":
        template = create(args.session)
        with args.path.open("x", encoding="utf-8") as stream:
            json.dump(template, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
    report = audit(args.path, ready=getattr(args, "ready", False), close=getattr(args, "close", False))
    print(json.dumps(report, ensure_ascii=False))
    return int(args.action == "check" and args.complete and not report["allReportedPass"])


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"invalid verification record: {exc}", file=sys.stderr)
        sys.exit(2)
