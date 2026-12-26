"""Offline four-service RC3 body audit for TB1 clock diagnostics. No signing or RPC."""
from collections import Counter
from contextlib import ExitStack
import gzip
import re
import json
from pathlib import Path
import sys

import testnet12_tb1_freeze_occupancy as counts
from testnet12_first_lead_bootstrap import _header
from testnet12_selected_carrier import raw, verify_body
from testnet12_public_fence_preflight import require
from testnet12_mad2_first_preflight import document

LIFECYCLE = "4b" + "00"*19
COINBASE = "01" + "00"*19
NATIVE = "00"*20


def bind(row, block):
    """Verify commitments, tx order and selected header fields, excluding mutable peer metadata."""
    key = row[0]
    class Stored:
        def call(self, method, params):
            require(method == "getBlock" and params == dict(hash=key, includeTransactions=False), "unexpected read")
            return {"block": block}

    header, meta, _ = _header(Stored(), key, True)
    txs = block["transactions"]
    require(not meta["isHeaderOnly"] and txs and txs[0]["subnetworkId"] == COINBASE
            and all(t["subnetworkId"] != COINBASE for t in txs[1:]), "wrong coinbase")
    require(row == [key, header["blueScore"], header["daaScore"], header["timestamp"],
                    meta["selectedParentHash"], len(txs), meta["blockKind"]], "different selected history")
    ids = [t["verboseData"]["transactionId"] for t in txs]
    require(len(set(ids)) == len(ids) and ids == meta["transactionIds"]
            and verify_body(block, key, ids[0], txs[0]["verboseData"]["hash"]), "wrong body")
    return [(t["subnetworkId"], t["verboseData"]["hash"],
             raw(t["payload"])[:8].hex() if t["subnetworkId"] == LIFECYCLE else None) for t in txs]


def bracket(root, digest):
    observations = []
    pins = []
    for name in ("begin", "end"):
        row = document((root / (name+".json")).read_bytes())
        require(row["traceHash"] == digest and len(row["observations"]) == len(row["services"]) == 4, "wrong capture")
        for offset in (0, 2):
            counts._pair([v[:2] for v in row["observations"][offset:offset+2]])
        peers = [v[0] for v in row["observations"]]
        require(len({p["peer"] for p in peers}) == 4 and
                all(all(p[k] == v for k,v in counts.RC3.items()) for p in peers), "different RC3 identities")
        require(all(v[1] == row["observations"][0][1] for v in row["observations"]), "different selected heads")
        services = row["services"]
        require(all(all(re.fullmatch("[a-f0-9]{64}", v.get(k, "")) for k in ("boot", "cmdline", "service", "exe"))
                    and re.fullmatch("[a-f0-9]{32}", v.get("InvocationID", ""))
                    and v.get("unit") and str(v.get("MainPID")).isdecimal() for v in services)
                and len({v["exe"] for v in services}) == 1
                and len({v["boot"] for v in services}) == 4, "incomplete or duplicated service pins")
        require(len({v["InvocationID"] for v in row["services"]}) == 4
                and all(v["ActiveState"] == "active" and int(v["MainPID"]) > 1 for v in row["services"]),
                "unbound service")
        pins.append((peers, [{k:v for k,v in r.items() if k not in ("db","disk","availableKiB")} for r in row["services"]]))
        observations.append(row["observations"][0][1]["daa"])
    require(pins[0] == pins[1] and observations[0] <= observations[1], "changed service or observation")
    return observations


def audit(trace, root):
    meta = counts.analyze(trace)
    bracket_daa = bracket(root, meta["traceSha256"])
    rows = document(trace)["trace"]
    require(bracket_daa[0] >= rows[-1][2], "capture predates the trace tip")
    subnets, tags, kinds = Counter(), Counter(), Counter()
    audited = []
    with ExitStack() as stack:
        files = [stack.enter_context(gzip.open(root / f"{i}.jsonl.gz","rb")) for i in range(4)]
        for i,row in enumerate(rows):
            if row[5] == 1 and row[6] == "LEGACY_HEARTBEAT":
                continue
            data = [bind(row, document(f.readline(32*1024*1024))) for f in files]
            require(all(x == data[0] for x in data), "different confirmed body contents")
            ordinary = data[0][1:]
            subnets.update(x[0] for x in ordinary)
            lifecycle = [x[2] for x in ordinary if x[0] == LIFECYCLE]
            tags.update(lifecycle)
            kind = ("coinbaseOnly" if not ordinary else "lifecycle" if lifecycle else
                    "nativeOnly" if all(x[0] == NATIVE for x in ordinary) else "other")
            kinds[kind] += 1
            audited.append(dict(index=i, block=row[0], kind=kind, lifecycleTags=lifecycle))
        require(all(not f.read(1) for f in files), "trailing body")
    return dict(trace=meta["traceSha256"], bracketDaa=bracket_daa, peers=4, observed=len(audited),
                counts=kinds, subnets=subnets, tags=tags, rows=audited,
                closeAdmissionProven=False, signingAuthorized=False)


if __name__ == "__main__":
    print(json.dumps(audit(Path(sys.argv[1]).read_bytes(), Path(sys.argv[2])), sort_keys=True))
