"""Check serial first-enrollment and paid miner recovery Cargo logs.

Use a separate node run (kaspad --features evm --lib) and CLI run
(misaka-cli --lib --bin misaka). A log alone does not verify compilation,
source identity, deployment, or public registration.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re

from testnet12_linux_cases import CARGO, SUMMARY, SCOPE_SHA as LINUX_SHA, target_label

INVENTORY = (Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-fence-30835-rc1"
             / "first-enrollment-scope-298.json")
SCOPE_SHA = "0fbeacc3d6775c4a0d58921e801adada5471fc244372a492a30d935bc6d9fadb"
RESUME = INVENTORY.with_name("resume-scope-306.json")
RESUME_SHA = "20760c29956e58372ea17c25286c2d404b138b07fa13e75e4824c41130f85f4b"
WIRE = INVENTORY.with_name("wire-remote-scope-306.json")
WIRE_SHA = "40ab2d952445f283d041488b6b46ec00bfc244f8b0965cc4bb5dbaea7e82fbf2"
ROLE = INVENTORY.with_name("role-scope-307.json")
ROLE_SHA = "d57e0736acea11640d971bfd5f88ff8e71747129fe379d6ad299eaac72852d70"
QUORUM = INVENTORY.with_name("quorum-scope-309.json")
QUORUM_SHA = "0c09755937f2008f664c27c04e9f90be29358452879d373bfcaf57b4f332daa6"
RESTART = INVENTORY.with_name("restart-scope-310.json")
RESTART_SHA = "a16b1c49d2a529a12fa27c5e5b5645841cc51a4169a2a3929249578efa43956e"
CUTS = INVENTORY.with_name("cuts-scope-311.json")
CUTS_SHA = "9603b40b911f57c9c878e49fc2e223f4fa2d1b34de181ac46ecb96d28c9ec014"
MERGE = INVENTORY.with_name("merge-scope-312.json")
MERGE_SHA = "f49781fb3e7219c7fb37edfcd15bb6d1646f1e204f95788d49e600dd65bf229e"
REJOIN = INVENTORY.with_name("rejoin-scope-314.json")
REJOIN_SHA = "ce36a8c8b6ce318f777892edd065d14fa8a724f43744eeb9aae454d6b4d6bd66"
TEMPLATE = INVENTORY.with_name("template-scope-325.json")
TEMPLATE_SHA = "57e10185a93fc78805ad9edf827c3ae87d47bcf98951686cb7c2a6d0db386267"
PHASE = INVENTORY.with_name("public-phase-scope-327.json")
PHASE_SHA = "a35dc6e3b92e80234dde52a3f5520dcba3c98e6b563d518acf6cdb042218c8e4"
EXCLUSIVE = INVENTORY.with_name("exclusive-scope-363.json")
EXCLUSIVE_SHA = "7817232963c2e542113ece8b3852318a62501c6200844ea03f4e583863b4f139"
TARGETS = {"node": ("kaspad_lib",), "cli": ("misaka_cli", "misaka")}
# resume-* is the independent change regression. delta-* runs only new
# names when the two older suites run on the exact same integrated source.
for prefix in ("resume", "delta"):
    TARGETS.update({f"{prefix}-cli": TARGETS["cli"], f"{prefix}-core": ("kaspa_consensus_core",),
                    f"{prefix}-remote": ("misaka_palw_remote",)})
TARGETS["resume-node"] = TARGETS["node"]
# Replacement for the eight remote cases in either series, not a second run.
TARGETS["wire-remote"] = TARGETS["resume-remote"]
# One integrated run per target, alongside linux-scope-286 on the same source.
for group in ("node", "core", "remote", "cli"):
    TARGETS["combined-" + group] = TARGETS["resume-" + group]
TARGETS["combined-consensus"] = ("kaspa_consensus",)
# For the next source only, replace the consensus group without changing the running candidate's inventory.
TARGETS["exclusive-consensus"] = TARGETS["combined-consensus"]
TARGETS["combined-remote"] = ("misaka_palw_remote", "palw_remote_miner")


def pinned(path, digest):
    raw = path.read_bytes()
    if sha256(raw).hexdigest() != digest:
        raise ValueError(f"changed test inventory: {path.name}")
    return json.loads(raw)


def prior_names():
    previous = pinned(INVENTORY.with_name("linux-scope-286.json"), LINUX_SHA)
    enrollment = pinned(INVENTORY, SCOPE_SHA)["targets"]
    return set(previous["regression"] + previous["wallet"]).union(*enrollment.values())


def inventory_for(kind):
    if kind == "exclusive-consensus":
        return EXCLUSIVE, EXCLUSIVE_SHA
    if kind.startswith("combined-"):
        return PHASE, PHASE_SHA
    if kind == "wire-remote":
        return WIRE, WIRE_SHA
    if kind.startswith(("resume-", "delta-")):
        return RESUME, RESUME_SHA
    return INVENTORY, SCOPE_SHA


def scope_digest(kind):
    return inventory_for(kind)[1]


def expected(kind):
    targets = pinned(*inventory_for(kind))["targets"]
    skip = prior_names() if kind.startswith("delta-") else set()
    planned = {name: [case for case in targets[name] if case not in skip] for name in TARGETS[kind]}
    if not all(planned.values()):
        raise ValueError("empty regression selection")
    return planned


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
    return dict(inventorySha256=scope_digest(kind), logSha256=sha256(log).hexdigest(),
                passedByTarget={key: len(value) for key, value in seen.items()}, coverageOnly=True,
                **({"kind": kind, "priorInventories": [LINUX_SHA, SCOPE_SHA]} if kind.startswith("delta-")
                   else {"kind": kind, "priorInventories": [LINUX_SHA, PHASE_SHA], "replaces": "combined-consensus"}
                   if kind == "exclusive-consensus"
                   else {"kind": kind, "priorInventories": [LINUX_SHA]} if kind.startswith("combined-") else {}))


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
