"""Unsigned, offline inventory of the 4,200-row paired RC3 getBlock capture.

The saved count is len(verboseData.transactionIds), including coinbase even
with includeTransactions=False. blockKind comes from the header. See
rpc/service/src/converter/consensus.rs and check_only_one_coinbase in
consensus/src/pipeline/body_processor/body_validation_in_isolation.rs.

In private_tb1_close.rs the common TB1SFR01 branch filters PALW_LIFECYCLE
before checking uniqueness. A short-freeze certificate is a later carrier,
separate from the EXEC, PANEL and ROLE closes (RFC-0006). This diagnostic
assesses neither those closes nor candidate inclusion, Mass or reservations.
It assumes the supplied selected-block observations are authentic.
"""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

from testnet12_first_lead_history import RC3
from testnet12_mad2_first_preflight import document
from testnet12_public_fence_preflight import digest64, require, uint

SOURCE = "selected-header-pair-not-activation-evidence"
# palw_block_kind_v1 also returns "" for an unclassified header.
KINDS = ("LEGACY_HEARTBEAT", "REAL", "EXEC", "FALLBACK", "LEGACY_FLOOR", "")


def classify(row):
    """Classify evidence of existing lifecycle transactions, never slot eligibility."""
    require(isinstance(row, list) and len(row) == 7, "expected seven getBlock fields")
    block, blue, daa, timestamp, parent, count, kind = row
    require(digest64(block) and digest64(parent) and block != parent, "invalid block or parent")
    require(uint(blue) and uint(daa) and uint(timestamp), "invalid header clocks")
    require(uint(count) and count >= 1 and kind in KINDS, "invalid transaction count or kind")
    return "coinbaseOnly" if count == 1 else "unknown"


def _pair(rows):
    require(isinstance(rows, list) and len(rows) == 2, "expected two pins")
    peers = []
    for item in rows:
        require(isinstance(item, list) and len(item) == 2, "invalid pin")
        who, point = item
        require(isinstance(who, dict) and all(who.get(k) == v for k, v in RC3.items())
                and isinstance(who.get("peer"), str) and who["peer"].strip()
                and uint(who.get("importEpoch")), "invalid RC3 peer")
        require(isinstance(point, dict)
                and all(digest64(point.get(k)) for k in ("block", "parent", "palwCommitment", "utxoCommitment"))
                and point["block"] != point["parent"]
                and all(uint(point.get(k)) for k in ("blue", "daa", "virtualDaa", "nowDaa"))
                and point["virtualDaa"] >= point["daa"]
                and point["nowDaa"] == max(point["virtualDaa"], point["daa"] + 1), "invalid selected point")
        peers.append(who)
    require(peers[0]["peer"] != peers[1]["peer"] and rows[0][1] == rows[1][1], "inconsistent pair")
    return peers, rows[0][1]


def analyze(raw: bytes):
    capture = document(raw)
    require(capture.get("source") == SOURCE and type(capture.get("at")) in (int, float)
            and capture["at"] > 0, "invalid paired capture")
    peers, start = _pair(capture.get("pins"))
    after_peers, after = _pair(capture.get("after"))
    require(peers == after_peers and after["daa"] >= start["daa"], "changed peers or regressed DAA")
    rows = capture.get("trace")
    require(isinstance(rows, list) and len(rows) == 4200, "incomplete paired capture")
    counts = Counter(classify(row) for row in rows)
    blocks = {row[0] for row in rows}
    require(len(blocks) == len(rows) and rows[0][4] not in blocks, "repeated block or cycle")
    require(all(b[4] == a[0] and b[1] > a[1] and b[2] - a[2] in (0, 1)
                for a, b in zip(rows, rows[1:])), "invalid selected edge")
    require(rows[-1][:3] == [start["block"], start["blue"], start["daa"]]
            and rows[-1][4] == start["parent"], "trace tip differs from pins")
    kinds = Counter((row[6], row[5]) for row in rows)
    return dict(traceSha256=sha256(raw).hexdigest(), rows=len(rows),
                evidence="selected getBlock transaction ID counts only",
                unknownReason="non-coinbase transaction subnetworks absent from trace",
                blueRange=[rows[0][1], rows[-1][1]], daaRange=[rows[0][2], rows[-1][2]],
                coinbaseOnly=counts["coinbaseOnly"], unknown=counts["unknown"],
                nonHeartbeatCoinbaseOnlyBlue=[r[1] for r in rows if r[5] == 1 and r[6] != "LEGACY_HEARTBEAT"],
                byKindAndCount=[dict(kind=k, transactionIds=n, rows=c) for (k, n), c in sorted(kinds.items())],
                provenLifecycleConflicts=0, closeAssessed=False, shortFreezeAdmissionAssessed=False,
                signed=False, accepted=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(analyze(args.trace.read_bytes()), indent=2))
    except (OSError, ValueError) as error:
        parser.error(str(error))
