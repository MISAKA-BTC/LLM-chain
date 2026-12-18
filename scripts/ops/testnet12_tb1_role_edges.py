"""Compare ROLE funding clocks on selected edges. No selection or signature is performed."""
from bisect import bisect_left
from collections import Counter
from itertools import pairwise
import json
from pathlib import Path
import sys

from testnet12_blue_merges import E, read
from testnet12_public_fence_preflight import require
from testnet12_registrant_observation import digest
from testnet12_tb1_history import distribution, earliest_publication, project


def role_edges(rows, schedule, service_end):
    """Rows oldest first. Use complete ROLE suffixes only, independent of EXEC/PANEL success."""
    scores, daas = [r[1] for r in rows], [r[2] for r in rows]
    cuts = schedule["vssAndFreezeBlue"]
    release = schedule["releaseFromDaa"]
    end = min(service_end, schedule["deadlineExclusiveDaa"])
    require(rows and len(cuts) == 6 and 0 < release < end and cuts[0] > 0
            and all(a < b for a, b in pairwise(cuts))
            and all(a < b for a, b in pairwise(scores)) and all(a <= b for a, b in pairwise(daas)), "invalid ROLE trace")
    counts, spare, witnesses = Counter(), [], []
    for origin, (_, base, daa, _) in enumerate(rows):
        target = base + cuts[-1]
        if target > scores[-1] or daa + end > daas[-1]:
            break
        i = bisect_left(scores, target, origin + 1)
        stop = bisect_left(daas, daa + end, origin + 1)
        exact, before = scores[i] == target, daas[i] < daa + release
        # Crossings missed by the +1 assumption, and premature funding on
        # a jump past the cut, are different errors. No credit for either miss.
        old_blue = scores[i - 1] + 1 == target
        due = exact and before
        holder = old_blue and before
        cli = old_blue and daas[i - 1] < daa + release
        counts["complete"] += 1
        counts["absent"] += not exact
        counts["exactButLate"] += exact and not before
        counts["exactInTime"] += due
        counts["missedByPlusOne"] += due and not old_blue
        counts["holderFalsePositive"] += holder and not due
        counts["cliFalsePositive"] += cli and not due
        if (cli, holder) != (due, due):
            witnesses.append([rows[origin][0], rows[i - 1][0], rows[i][0], target, daa + release, cli, holder, due])
        if not due:
            continue
        anchors = all(scores[bisect_left(scores, base + n)] == base + n for n in cuts[:5])
        counts["withRoleAnchors"] += anchors
        counts["missedWithRoleAnchors"] += anchors and not old_blue
        pub = earliest_publication(rows, i, daa + release, daa + end, stop)
        if pub is not None:
            # After the ROLE publication, four separate key carriers and
            # the predecessor certificate must all precede the original end.
            remaining = stop - 1 - pub
            spare.append(remaining - 5)
            counts["publication"] += 1
            counts["fiveMore"] += remaining >= 5
            counts["fiveMoreAndRoleAnchors"] += remaining >= 5 and anchors
    return dict(counts=counts, spareSelectedAfterFive=distribution(spare), disagreementsSha256=digest(witnesses),
                scope="Clock only. Excludes VSS contents, custody, fees, selection, activation and execution.")


def review(report, peers):
    result = {}
    reference = read(E/"tb1-close-diagnostics-306.json")
    four = None
    if len(peers) == 4:
        four = report["results"]
        report = report["audit"]
    require(report["auditSha256"] == reference["auditSha256"], "unexpected native reader")
    native = report["native"]
    for wide, name in ((False, "paidPreview"), (True, "doubleBluePreview")):
        test = project(report, peers, paid=True, double_blue=wide)
        if four is not None:
            require(test == four[name], "different four-peer replay")
        preview = native["sharedSeats"][name]
        edges = role_edges(peers[0]["data"][::-1], preview["relativeRounds"]["ROLE"], preview["serviceUntilExclusive"])
        counts = edges["counts"]
        require(counts["complete"] == test["complete"] and
                counts["exactButLate"] + counts["exactInTime"] == test["independentCloseChecks"]["exactRole"],
                "ROLE sample differs from full clock")
        result[name] = edges
    if len(peers) == 3:
        require(test["traceSha256"] == reference["traceSha256"]
                and report["nativeInputSha256"] == reference["captures"][-1]["nativeInputSha256"],
                "unexpected three-peer baseline")
    return dict(peers=len(peers), traceSha256=test["traceSha256"], fromDaa=test["first"][2], throughDaa=test["last"][2],
                actualRecovery=False, actualTransactions=False, results=result)


if __name__ == "__main__":
    print(json.dumps(review(read(Path(sys.argv[1])), [read(Path(p)) for p in sys.argv[2:]]), indent=2, sort_keys=True))
