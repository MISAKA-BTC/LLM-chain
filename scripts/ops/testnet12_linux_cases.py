"""Compare serial Rust harness output with the pinned Testnet12 integration scope.

This checks test coverage only. Source, build status and deployment remain separate.
"""
from collections import Counter
from dataclasses import dataclass, field
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

from testnet12_linux_regression_follow import CHILD

SCOPE_SHA = "11c650e22e84ee7fd5f7b468b9db8a9ae69bfcbe739249a7609f5caf007793de"
PARENT = CHILD.rsplit("::", 1)[0] + "::rfc12_reserve_drip_reorg_and_cold_restart_conserve_actual_coinbase_utxos"
LOOPBACK = "T12 loopback pages=65 response_protobuf_bytes=542265870 grpc_body_bytes=507228535"
SUMMARY = re.compile(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out; finished in [0-9.]+s")


@dataclass
class Group:
    declared: int
    pending: str = ""
    passed: list[str] = field(default_factory=list)


def validate(text, expected, *, wallet=False):
    groups = []
    main = Counter()
    children = 0
    summaries = 0
    for number, line in enumerate(text.splitlines(), 1):
        start = re.fullmatch(r"running (\d+) tests?", line)
        case = re.fullmatch(r"test ([a-zA-Z_0-9:]+) \.\.\. (.*)", line)
        if start:
            if groups and (len(groups) != 1 or groups[-1].pending != PARENT or start[1] != "1"):
                raise ValueError(f"unexpected nested run at {number}")
            groups.append(Group(int(start[1])))
        elif line.startswith("test result:"):
            end = SUMMARY.fullmatch(line)
            if not groups or not end or (wallet and int(end[2])):
                raise ValueError(f"unsuccessful or missing test group at {number}")
            group = groups.pop()
            if group.pending or group.declared != int(end[1]) or len(group.passed) != group.declared:
                raise ValueError(f"test group count mismatch at {number}")
            if groups:
                if group.passed != [CHILD]:
                    raise ValueError("unexpected subprocess test")
                children += 1
            else:
                summaries += 1
                main.update(group.passed)
        elif case or line == "ok":
            if not groups:
                raise ValueError(f"orphan result at {number}")
            group = groups[-1]
            if case:
                if group.pending or case[2].startswith(("ignored", "FAILED")):
                    raise ValueError(f"missing pass or skipped case at {number}")
                group.pending = case[1]
                if case[2] != "ok":  # --nocapture may print diagnostics before a standalone ok
                    continue
            if not group.pending:
                raise ValueError(f"stray ok at {number}")
            group.passed.append(group.pending)
            group.pending = ""
    if groups or not summaries or (wallet and summaries != 1):
        raise ValueError("missing or unfinished group")
    wanted = Counter(expected)
    if not wanted or set(wanted.values()) != {1} or main != wanted:
        raise ValueError(f"scope mismatch missing={wanted-main} extra={main-wanted}")
    if children != (0 if wallet else 2):
        raise ValueError("subprocess count mismatch")
    if not wallet and text.splitlines().count(LOOPBACK) != 1:
        raise ValueError("loopback count or payload mismatch")
    return dict(distinct=len(main), subprocesses=children, groups=summaries)


def verify(scope, kind, log):
    if sha256(scope).hexdigest() != SCOPE_SHA:
        raise ValueError("unrecognized test inventory")
    result = validate(log.decode(), json.loads(scope)[kind], wallet=kind == "wallet")
    return dict(result, kind=kind, sha256=sha256(log).hexdigest())


if __name__ == "__main__":
    inventory, kind, log = sys.argv[1:]
    print(json.dumps(verify(Path(inventory).read_bytes(), kind, Path(log).read_bytes())))
