"""Check serial first-enrollment Cargo logs independently of the earlier Linux suite.

Use a separate node run (kaspad --features evm --lib) and CLI run
(misaka-cli --lib --bin misaka). A log alone does not verify compilation,
source identity, deployment, or public registration.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re

from testnet12_linux_cases import CARGO, SUMMARY, target_label

INVENTORY = (Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-fence-30835-rc1"
             / "first-enrollment-scope-298.json")
SCOPE_SHA = "0fbeacc3d6775c4a0d58921e801adada5471fc244372a492a30d935bc6d9fadb"
TARGETS = {"node": ("kaspad_lib",), "cli": ("misaka_cli", "misaka")}


def expected(kind):
    raw = INVENTORY.read_bytes()
    if sha256(raw).hexdigest() != SCOPE_SHA:
        raise ValueError("changed first-enrollment inventory")
    targets = json.loads(raw)["targets"]
    return {name: targets[name] for name in TARGETS[kind]}


def verify(kind, log):
    planned = expected(kind)
    seen = {}
    target = None
    started = False
    for number, line in enumerate(log.decode("utf-8").splitlines(), 1):
        if line.lstrip().startswith("Running "):
            match = CARGO.fullmatch(line)
            if (target or not match or match[2] not in planned or match[2] in seen
                    or match[1] != target_label(match[2])):
                raise ValueError(f"unexpected executable at {number}")
            target = match[2]
            seen[target] = []
        elif line.startswith("running "):
            if target is None or started or line != f"running {len(planned[target])} tests":
                raise ValueError(f"wrong case count at {number}")
            started = True
        elif line.startswith("test result:"):
            summary = SUMMARY.fullmatch(line)
            if (not started or not summary or int(summary[1]) != len(planned[target])
                    or sorted(seen[target]) != planned[target]):
                raise ValueError(f"missing, repeated or unsuccessful test at {number}")
            target = None
            started = False
        elif line.startswith("test "):
            case = re.fullmatch(r"test ([A-Za-z_0-9:]+) \.\.\. ok", line)
            if not started or not case or case[1] not in planned[target] or case[1] in seen[target]:
                raise ValueError(f"wrong target, unplanned result or duplicate at {number}")
            seen[target].append(case[1])
        elif (line.startswith(("error:", "error[", "failures:")) or line == "ok"
              or (started and line.strip())):
            raise ValueError(f"unexpected output in serial Cargo log at {number}")
    if target or set(seen) != set(planned):
        raise ValueError("missing or unfinished executable")
    return dict(inventorySha256=SCOPE_SHA, logSha256=sha256(log).hexdigest(),
                passedByTarget={key: len(value) for key, value in seen.items()}, coverageOnly=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=TARGETS)
    parser.add_argument("log", nargs="?", type=Path)
    parser.add_argument("--filters", action="store_true", help="print exact libtest arguments, one per line")
    args = parser.parse_args()
    if args.filters and args.log is None:
        print("--test-threads=1", "--exact", *(name for group in expected(args.kind).values() for name in group), sep="\n")
    elif not args.filters and args.log:
        print(json.dumps(verify(args.kind, args.log.read_bytes()), sort_keys=True))
    else:
        parser.error("supply one Cargo log or --filters")
