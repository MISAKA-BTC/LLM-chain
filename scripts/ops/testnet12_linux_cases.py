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
LOOPBACK = re.compile(r"T12 loopback pages=65 response_protobuf_bytes=542265870 grpc_body_bytes=([1-9][0-9]{8})")
DECODED = re.compile(
    r"transport mono_us=[0-9]+ event=proof_page_decoded stream=([1-9][0-9]{0,19}) "
    r"offset=([0-9]+) end=([0-9]+) page=([0-9]+) proof_bytes=([0-9]+) unique=([0-9]+) "
    r"complete=(true|false) compressed=true levels=(.*)"
)
LOOP_CASE = "t12_proof_pages_cross_loopback_with_the_normal_router_and_frame_limit"
TARGETS = {
    "kaspa_consensus": ("model", "pipeline"),
    "kaspa_consensus_core": ("palw_native_resource_v1",),
    "kaspa_p2p_flows": ("flowcontext", "v8", "flow_context"),
    "kaspa_p2p_lib": (),
    "registration_recheck": ("registration_rechecks_after_ready_on_inbound_and_outbound",
                             "registration_retains_the_live_peer_on_a_duplicate_key"),
    "testnet12_large_proof": ("large_t12_proof_restarts_at_zero_and_round_trips_above_the_old_frame_cap",),
    "testnet12_proof_loopback": (LOOP_CASE,),
    "kaspa_rpc_service": ("service",),
    "kaspa_wallet_core": (),
    "kaspad_lib": ("palw_producer",),
    "misaka_cli": ("paid_hex64", "mad2_enrollment"),
    "misaka": ("public_gc2", "paid_submission", "wallet"),
    "misaka_dnsseeder": ("tests",),
}
CARGO = re.compile(r"\s*Running (.+) \((?:[^()]+/)?([a-zA-Z_0-9]+)-[a-f0-9]{16}\)")


def target_label(name):
    if name == "palw_remote_miner":
        return "unittests src/bin/palw-remote-miner.rs"
    if name in ("testnet12_proof_loopback", "testnet12_large_proof", "registration_recheck"):
        return f"tests/{name}.rs"
    return "unittests src/main.rs" if name in ("misaka", "misaka_dnsseeder") else "unittests src/lib.rs"


SUMMARY = re.compile(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; (\d+) filtered out; finished in [0-9.]+s")


@dataclass
class Group:
    declared: int
    pending: str = ""
    passed: list[str] = field(default_factory=list)


def validate(text, expected, *, wallet=False, cargo=False):
    targets = set()
    target = None
    measured = None
    stream = None
    pages = 0
    groups = []
    main = Counter()
    children = 0
    summaries = 0
    for number, line in enumerate(text.splitlines(), 1):
        start = re.fullmatch(r"running (\d+) tests?", line)
        case = re.fullmatch(r"test ([a-zA-Z_0-9:]+) \.\.\. (.*)", line)
        if line.lstrip().startswith("Running "):
            label = CARGO.fullmatch(line)
            if not cargo or groups or target or not label or label[2] not in TARGETS or label[2] in targets:
                raise ValueError(f"unexpected executable at {number}")
            target = label[2]
            if label[1] != target_label(target):
                raise ValueError(f"unexpected target source at {number}")
            targets.add(target)
        owner = case[1] if case else groups[-1].pending if groups else None
        payload = case[2] if case else line
        if owner == LOOP_CASE and "event=proof_page_decoded" in payload:
            # The seeded fixture has fixed page boundaries. The receiver chooses
            # a fresh fixed64 ID for every run, so compressed length can vary.
            page = DECODED.fullmatch(payload)
            if not page or measured is not None or pages >= 65 or int(page[1]) >= 2**64:
                raise ValueError(f"invalid loopback page at {number}")
            if stream is None:
                stream = page[1]
            start_at = pages * 989
            pages += 1
            last = pages == 65
            size = 5964889 if last else 8379690 if pages == 1 else 8379693 if pages <= 17 else 8379694
            expected_page = (start_at, min(64000, pages*989), pages, size, 989 if pages == 1 else 997)
            if (page[1] != stream or tuple(map(int, page.groups()[1:6])) != expected_page
                    or page[7] != ("true" if last else "false")
                    or page[8] != ("[32000, 0, 32000]" if last else "[]")):
                raise ValueError(f"different loopback page at {number}")
        if "T12 loopback pages=" in line:
            counter = LOOPBACK.fullmatch(payload)
            if (wallet or measured is not None or len(groups) != 1 or owner != LOOP_CASE or pages != 65
                    or not counter or not (320 << 20) < int(counter[1]) < 542265870):
                raise ValueError(f"unexpected loopback measurement at {number}")
            measured = int(counter[1])
        if start:
            if cargo and not target:
                raise ValueError(f"unattributed test group at {number}")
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
                if cargo and any(name.split("::", 1)[0] not in TARGETS[target] for name in group.passed):
                    raise ValueError(f"case outside executable {target}")
                target = None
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
    if cargo and (target or targets != TARGETS.keys() or summaries != len(TARGETS)):
        raise ValueError("missing or extra regression executable")
    if not wallet and not measured:
        raise ValueError("loopback count or payload mismatch")
    totals = dict(distinct=len(main), subprocesses=children, groups=summaries)
    if not wallet:
        totals.update(pages=pages, responseProtobufBytes=542265870, grpcBodyBytes=measured)
    return totals


def verify(scope, kind, log):
    if sha256(scope).hexdigest() != SCOPE_SHA:
        raise ValueError("unrecognized test inventory")
    result = validate(log.decode(), json.loads(scope)[kind], wallet=kind == "wallet", cargo=kind == "regression")
    return dict(result, kind=kind, sha256=sha256(log).hexdigest())


if __name__ == "__main__":
    inventory, kind, log = sys.argv[1:]
    print(json.dumps(verify(Path(inventory).read_bytes(), kind, Path(log).read_bytes())))
