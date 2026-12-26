"""Replay a pinned RC3 path as offline isolated Devnet diagnostics. No node or permit."""

import argparse
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path

from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import require
from testnet12_tb1_carrier_screen import compare
from testnet12_tb1_first_window import _checked_trace
from testnet12_tb1_g1_adoption import INITIAL
from testnet12_tb1_history import distribution, increments
from testnet12_tb1_trial_progress import verify_child


def load_capture(raw, expected):
    require(sha256(raw).hexdigest() == expected, 'changed selected capture')
    capture = document(raw)
    rows = _checked_trace(capture)
    require(INITIAL[2][1] < len(rows) <= 10_000_000 // 900, 'outside carrier screen bounds')
    return capture


def fixture(rows, source):
    # Never synthesize an intermediate block when Blue advances by two or more.
    steps = [dict(parent=b[4], block=b[0], blueDelta=b[1]-a[1], daaDelta=b[2]-a[2],
                  elapsedMs=b[3]-a[3], transactions=b[5], algo=b[6]) for a, b in pairwise(rows)]
    return dict(format='tb1-selected-deltas-v1', sourceSha256=source, diagnosticOnly=True,
                launchAuthorized=False, signingAuthorized=False, initial=rows[0], steps=steps)


def replay(raw, expected, *, supplied=None):
    capture = load_capture(raw, expected)
    rows = capture['trace']
    original = fixture(rows, expected)
    data = original if supplied is None else supplied
    # Strict JSON comparison also rejects booleans in place of numeric 0 or 1.
    require(same(data, original), 'fixture differs from pinned selected path')
    rebuilt = [data['initial']]
    heartbeat_checks = 0
    for step, observed in zip(data['steps'], rows[1:], strict=True):
        previous = rebuilt[-1]
        row = [step['block'], previous[1]+step['blueDelta'], previous[2]+step['daaDelta'],
               previous[3]+step['elapsedMs'], step['parent'], step['transactions'], step['algo']]
        require(row[4] == previous[0] and same(row, observed), 'selected child mismatch')
        if row[6] == 8:
            # This projection tests the private drive's heartbeat predicate only.
            # Neither the full parent set nor per-edge virtual DAA was captured.
            before = dict(sink=previous[0], blue=previous[1], daa=previous[2], virtual=observed[2])
            child = dict(parent=row[4], parents=[row[4]], blue=row[1], daa=row[2],
                         transactions=row[5], algo=row[6])
            verify_child(before, child, transactions=observed[5])
            heartbeat_checks += 1
        rebuilt.append(row)

    carriers = compare(dict(capture, trace=rebuilt))
    require(same(carriers, compare(capture)), 'different carrier outcomes after replay')
    # Identical starts and horizon as compare(). Check just the existence of
    # the fixed EXEC/PANEL Blue cuts. Never shift a cut to its next child.
    scores = {row[1] for row in rebuilt}
    offsets = set(INITIAL[0]) | set(INITIAL[1])
    missing = sum(any(row[1]+cut not in scores for cut in offsets)
                  for row in rebuilt[:carriers['origins']])
    steps = data['steps']
    return dict(diagnosticOnly=True, launchAuthorized=False, signingAuthorized=False,
                activationAllowed=False, reservationVerified=False, sourceSha256=expected,
                traceRows=len(rows), selectedEdges=len(steps), first=rows[0][:4], last=rows[-1][:4],
                blueJumpEdges=sum(s['blueDelta'] > 1 for s in steps),
                skippedBlueScores=sum(s['blueDelta']-1 for s in steps),
                unchangedDaaEdges=sum(s['daaDelta'] == 0 for s in steps),
                elapsedMs=rebuilt[-1][3]-rebuilt[0][3],
                edgeMs=distribution([s['elapsedMs'] for s in steps]), **increments(rebuilt),
                projectedHeartbeat=dict(checked=heartbeat_checks, otherAlgoEdges=len(steps)-heartbeat_checks,
                                        assumedSingleParent=True, virtualFromChildDaa=True),
                fixedBlueExecPanel=dict(origins=carriers['origins'], missingCutOrigins=missing),
                hypotheticalCarrierScreen=carriers)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('capture', type=Path)
    cli.add_argument('--sha256', required=True)
    mode = cli.add_mutually_exclusive_group()
    mode.add_argument('--emit-fixture', action='store_true', help='print ordered diagnostic deltas')
    mode.add_argument('--check-fixture', type=Path, help='replay a saved fixture against the pinned capture')
    args = cli.parse_args()
    try:
        raw = args.capture.read_bytes()
        if args.emit_fixture:
            result = fixture(load_capture(raw, args.sha256)['trace'], args.sha256)
        else:
            supplied = document(args.check_fixture.read_bytes()) if args.check_fixture else None
            result = replay(raw, args.sha256, supplied=supplied)
    except (OSError, ValueError, TypeError, KeyError, IndexError) as exc:
        cli.error(str(exc))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == '__main__':
    main()
