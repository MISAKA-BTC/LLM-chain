"""Compare fixed Blue strides, without changing a published schedule or signing."""
import json

from testnet12_public_fence_preflight import require
from testnet12_registrant_observation import digest
from testnet12_tb1_native_preview import E, read, late_exec_rounds
from testnet12_tb1_rc3_cadence import rolling_closes
from testnet12_tb1_rc3_room import cycle, prefix_once


def horizons(scores, flags, rates, width):
    """Use the same starting point and fixed pair/stride across all generations."""
    plan = late_exec_rounds()
    require(len(scores) == len(flags) > 94 and width == 16 and all(type(f) is bool for f in flags),
            "incomplete first or steady interval")
    windows = {}
    constraints = []
    for start in (2, 94):
        rows = scores[start:]
        busy = flags[start+1:]
        bounds = rolling_closes(rows, plan, width, 368, generations=4, lifecycle=busy, local_packets=True)
        constraints.append(bounds)
        # A valid paired schedule must fit its own Blue increment, at every
        # generation, regardless of where the other sixteen cut scores land.
        viable = sorted(stride for a, p, stride in bounds[-1] if (a, p) == (394, 410))
        checks = {}
        for stride in sorted({736, 744, *viable}):
            run = cycle(rows, plan, (stride, 368), rates, width, generations=4,
                        lifecycle=busy, local_packets=True)
            for g, result in enumerate(run["generations"]):
                key = (394, 410, stride) if g else (394, 410)
                require(result["continuing"] <= bounds[g][key], "worker exceeded paid timing bound")
            checks[str(stride)] = run["generations"]
        windows[str(start)] = dict(steps=len(busy), occupied=sum(busy), blue=rows[-1][1]-rows[0][1],
                                  daa=rows[-1][2]-rows[0][2], possibleStrides=viable, trials=checks)
    overlap = []
    for left, right in zip(*constraints, strict=True):
        overlap.append(dict(left=len(left), right=len(right), sameSchedule=len(left.keys() & right.keys()),
                            samePair=len({k[:2] for k in left} & {k[:2] for k in right}),
                            strideRanges=[[min(k[2] for k in side), max(k[2] for k in side)]
                                         if side and len(next(iter(side))) == 3 else None for side in (left, right)]))
    once = {}
    for stride in (736, 744):
        trial = prefix_once(scores[2:], 92, flags[2:], plan, (stride, 368), rates, width,
                            generations=4, local_packets=True)
        once[str(stride)] = [sum(trial[g]["continuing"] for trial in trial["byExtraBlue"].values()) for g in range(4)]
    return dict(windows=windows, overlap=overlap, prefixOnce=once)


def replay():
    old = read(E/"tb1-rc3-room-550.json")
    new = read(E/"tb1-rc3-room-580.json")
    require(digest(new) == "96e49ddc316f0530b10e7291aea543dfcc0ec3f406119a24db98b6165ca0b99d"
            and new["previous"] == digest(old) and new["priorOccupancy"] == digest(old["occupied"])
            and old["selectedScores"] == new["selectedScores"][:225] and old["occupied"] == new["occupied"][:225]
            and new["phases"] == old["phases"] and new["peers"] == old["peers"] == 4,
            "changed four-node observations")
    reports = {}
    for snap in (old, new):
        key = str(snap["observation"]["point"]["daa"])
        reports[key] = horizons(snap["selectedScores"], snap["occupied"], snap["phases"], snap["finalWidth"])
    return dict(reports=reports, inputs=[digest(old), digest(new)], adopted=False, signingInput=False,
                scope="Unsigned diagnostics, local packets. Repeated selected increments, actual occupancy. "
                "Overlap permits all EXEC/PANEL Blue pairs, requires fixed DAA windows and stride 368. "
                "Full trials keep closes +394 and +410. No probability, protected Mass or future inclusion inferred.")


if __name__ == "__main__":
    print(json.dumps(replay(), sort_keys=True, indent=2))
