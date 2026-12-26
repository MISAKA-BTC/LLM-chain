"""Unsigned S2 calendar comparison. Not a source of signed or live plans."""
from bisect import bisect_left
from copy import deepcopy
from pathlib import Path

import testnet12_tb1_generation_calendar as calendar
import testnet12_tb1_generation_candidate as candidate
from testnet12_mad2_payments import canonical, document


def clock_bounds(history, ex, panel, cut):
    """Necessary limits even with every lifecycle slot unoccupied.

    Once the parent has reached EXEC release, allow one freeze, two edges
    to publication, an observing child, an Original and then PANEL close.
    A skip only increases the required Blue span. For the other direction,
    the last admissible close strictly precedes the PANEL DAA release.
    """
    base = history["snapshot"]["parent"]
    rows = [[base[k] for k in ("block", "blue", "daa")] + [0]]
    for b, d, _ in history["steps"]:
        rows.append([None, rows[-1][1]+b, rows[-1][2]+d, len(rows)])
    trace, steps, _ = calendar.g.repeat_scores(rows, 368, 1)
    daa = [row[2] for row in trace]
    earliest, latest = [], []
    for i in range(len(steps)):
        origin = trace[i][1]
        first = bisect_left(daa, daa[i]+ex) + 6
        last = bisect_left(daa, daa[i]+panel) - 1
        calendar.require(first < len(trace) and last < len(trace), "incomplete first release trace")
        earliest.append(trace[first][1]-origin)
        latest.append(trace[last][1]-origin)
    return dict(minimumPanelBlue=min(earliest), allPhasesLatestPanelBlue=min(latest),
                relaxedOrigins=sum(lo <= cut <= hi for lo, hi in zip(earliest, latest, strict=True)))


def search(identity, trial, *, indexed):
    """Bounded before-intent trial family. Never change a signed rule's shift."""
    candidate.plan(identity, **trial, indexed=indexed)
    parent = dict(block=trial["anchor"], blue=trial["blue"], daa=trial["daa"])
    clock = dict(snapshot=dict(parent=parent), steps=[[1, 0, False], [1, 1, False]])
    base = deepcopy(trial)
    for purpose in (0, 1):
        release = trial["windows"][purpose][0]
        cap = clock_bounds(clock, release, release, 0)["allPhasesLatestPanelBlue"]
        base["initial"][purpose][-1] = min(cap, base["initial"][purpose][-1])
    attempts = []
    for lead in range(16):
        test = deepcopy(base)
        test["successor"] = [[n-lead for n in cuts] for cuts in base["successor"]]
        try:
            report = candidate.preflight(identity, test, indexed=indexed)
        except ValueError as e:
            attempts.append(dict(lead=lead, refused=str(e)))
            continue
        diagnostic = report["isolatedAlternatingClock"]
        attempts.append(dict(lead=lead, **diagnostic))
        if diagnostic["fitsBothPhases"]:
            return test, attempts
    return None, attempts


def compare(data, name):
    source = data["trials"][name]
    test, attempts = search(data["identity"], source, indexed=data["indexed"])
    report = dict(attempts=attempts, signingAuthorized=False, nativeAdmissionConfirmed=False, accepted=False)
    if test is None:
        return report
    traces = {}
    for label, history in data["histories"].items():
        args = history, test, data["identity"]
        replay = calendar.simulate(*args, indexed=data["indexed"], generations=6, report_origins=True)
        common = (calendar.mixed_role_delays(*args, indexed=data["indexed"])["completedOrigins"]
                  if replay["completedOrigins"] else [])
        bounds = clock_bounds(history, test["windows"][0][0], test["windows"][1][0], test["initial"][1][-1])
        traces[label] = dict(bounds=bounds, earliestOutcomes=replay["outcomes"], commonOrigins=common)
    report.update(initial=test["initial"], successor=test["successor"], unchangedWindows=test["windows"], traces=traces)
    return report


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--trial", default="early")
    args = parser.parse_args()
    print(canonical(compare(document(args.evidence.read_bytes()), args.trial)).decode())
