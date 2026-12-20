"""Historical wall-time preflight for an unsigned G1 service calendar.

Header timestamps are proxies, never consensus clocks or bounds on future
work. The clean path excludes disputes and does not certify the selected
contract's eligibility, challenge expiry, quorum, or execution.
"""
from bisect import bisect_right
from collections import Counter
from dataclasses import asdict, dataclass

from testnet12_public_fence_preflight import require, uint
from tb1_common_recovery_request import earliest_publication


@dataclass(frozen=True)
class Costs:
    producer: int
    inventory_and_replay: int
    original_extra: int | None = None
    approval_extra: int | None = None
    final_extra: int | None = None

    def __post_init__(self):
        require(all(uint(v) and v > 0 for v in (self.producer, self.inventory_and_replay)), "missing execution time")
        require(all(v is None or uint(v) for v in (self.original_extra, self.approval_extra, self.final_extra)),
                "invalid extra time")


def retained():
    from testnet12_tb1_cli_timing import smol_final_slots
    source = smol_final_slots()  # verifies producer, artifact and inventory/replay evidence
    mac = source["mac"]
    return Costs(mac["minerMs"], mac["replayMs"]), dict(
        model="SmolLM2-1.7B", positions=98, run="single offline Mac HEX64",
        fixtureSha256=source["fixtureSha256"], retainedSha256=source["retainedSha256"])


def panel_slots(rows, publication, cutoff, occupied, origin, costs):
    """Assign distinct approval, observation and Final edges. No double counting.

    Use the last legal free Final edge. With nondecreasing times any earlier
    choice gives the signer no more time. Find the latest possible approval
    for that Final, and independently the earliest affordable approval to
    measure the remaining Final allowance.
    """
    observed = publication + 1
    last = bisect_right(rows, cutoff, key=lambda r: r[2]) - 1
    while last > observed and last-origin in occupied:
        last -= 1
    require(last >= observed+3, "no Final after PANEL observation")
    replay_room = final_room = None
    for approval in range(observed+1, last-1):
        if approval-origin in occupied:
            continue
        window = rows[approval][3]-rows[observed][3]
        after = rows[last][3]-rows[approval+1][3]
        if after >= (costs.final_extra or 0):
            replay_room = window
        if final_room is None and window >= costs.inventory_and_replay+(costs.approval_extra or 0):
            final_room = after
    return replay_room, final_room


class Review:
    def __init__(self, costs, source):
        self.costs = costs
        self.source = source
        self.traces = {}

    def observer(self, name, pattern):
        row = self.traces.setdefault(name, dict(checks=0, misses=Counter(), minima={}))

        def check(origin, generation, rows, index, busy, plan, intake_room, width):
            blue, daa = rows[origin][1:3]
            ex = index[blue+plan["EXEC"]["vssAndFreezeBlue"][-1]]
            panel = plan["PANEL"]
            close = index[blue+panel["vssAndFreezeBlue"][-1]]
            # The intake check uses positions relative to this recovery.
            # Keep the same occupancy and convert only the indices here.
            pub = earliest_publication(rows, close, daa+panel["releaseFromDaa"],
                                       daa+panel["deadlineExclusiveDaa"], len(rows),
                                       occupied={origin+i for i in busy})
            require(pub is not None, "lost PANEL publication")
            cutoff = rows[ex][2]+width
            g14, final = panel_slots(rows, pub, cutoff, busy, origin, self.costs)
            row["checks"] += 1
            for stage, room, need in (
                ("original", intake_room, self.costs.producer+(self.costs.original_extra or 0)),
                ("approval", g14, self.costs.inventory_and_replay+(self.costs.approval_extra or 0)),
                ("final", final, self.costs.final_extra or 0),
            ):
                if room is None or room < need:
                    row["misses"][stage] += 1
                if room is not None:
                    old = row["minima"].get(stage)
                    if old is None or room < old["roomMs"]:
                        row["minima"][stage] = dict(roomMs=room, slackMs=room-need, origin=origin,
                                                    generation=generation+1, lags=list(pattern), finalDaaLimit=cutoff)
        return check

    def report(self):
        require(set(self.traces) == {"registration", "allocation", "joined"}
                and all(v["checks"] == 64*6 for v in self.traces.values()), "incomplete historical time projection")
        missing = [k for k, v in asdict(self.costs).items() if v is None]
        passes = not any(v["misses"] for v in self.traces.values())
        return dict(costsMs=asdict(self.costs), source=self.source, traces=self.traces, unmeasured=missing,
                    fitsHistoricalLowerBound=passes, fitsSuppliedBudget=passes if not missing else None,
                    publicTimingConfirmed=False, signingAuthorized=False, isolatedTiming="no measured header intervals")
