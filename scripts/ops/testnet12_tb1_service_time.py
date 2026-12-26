"""Historical wall-time preflight for an unsigned G1 service calendar.

Header timestamps are proxies, never consensus clocks or bounds on future
work. The clean path excludes disputes and does not certify the selected
contract's eligibility, challenge expiry, quorum, or execution.
"""
from bisect import bisect_right
from collections import Counter
from dataclasses import asdict, dataclass
from hashlib import sha256
from re import fullmatch

from testnet12_mad2_first_preflight import document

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


@dataclass(frozen=True)
class Workload:
    """Identity of the intended job and the configuration used to time it.

    The job input digest covers the exact canonical Job input (including
    prompt and generation parameters). The execution profile digest covers
    the network contract, worker builds and producer/verifier environments.
    """

    model: str
    artifact_sha256: str
    job_input_sha256: str
    execution_profile_sha256: str
    positions: int
    generated_tokens: int

    def __post_init__(self):
        require(isinstance(self.model, str) and bool(self.model.strip()), "missing model")
        require(all(is_sha256(v) for v in (
            self.artifact_sha256, self.job_input_sha256, self.execution_profile_sha256,
        )), "missing workload digest")
        require(all(uint(v) and v > 0 for v in (self.positions, self.generated_tokens)),
                "missing workload size")


def is_sha256(value):
    return isinstance(value, str) and fullmatch("[0-9a-f]{64}", value) is not None


@dataclass(frozen=True)
class Measurement:
    """Caller-verified cost record from one ordinary paid-Job run.

    The evidence digest identifies a record covering all stages under this
    workload. Review checks the binding and projects the recorded costs;
    callers must authenticate the evidence and verify how it was measured.
    """

    workload: Workload
    costs: Costs
    evidence_sha256: str

    def __post_init__(self):
        require(isinstance(self.workload, Workload) and isinstance(self.costs, Costs)
                and is_sha256(self.evidence_sha256), "invalid timing measurement")


def pinned_document(path, expected):
    raw = path.read_bytes()
    require(is_sha256(expected) and sha256(raw).hexdigest() == expected, "timing input digest mismatch")
    return document(raw)


def pinned_timing(target_path, target_sha256, evidence_path, evidence_sha256):
    """Read independently pinned target and reviewed ordinary-worker event capture.

    Obtain the evidence digest from the reviewed capture out of band. A pin
    establishes file identity, so the reviewer must establish capture origin.
    Each stage uses its own local monotonic clock. No clocks are subtracted
    across workers. Selected readbacks bind the captured work to one Claim.
    """
    target = pinned_document(target_path, target_sha256)
    workload = Workload(**target)
    record = pinned_document(evidence_path, evidence_sha256)
    require(set(record) == {"schema", "workload", "claim", "stages"}
            and record["schema"] == "paid-job-worker-events-v1", "invalid worker timing capture")
    observed_workload = Workload(**record["workload"])
    require(observed_workload == workload, "worker timing workload mismatch")
    claim = record["claim"]
    require(isinstance(claim, str) and fullmatch("[0-9a-f]{128}", claim), "invalid observed claim")

    event_sets = {
        "original": ("exec_observed", "producer_finished", "original_submitted"),
        "approval": ("panel_observed", "inventory_replay_finished", "approval_submitted"),
        "final": ("approval_observed", "final_submitted"),
    }
    stages = record["stages"]
    require(isinstance(stages, dict) and set(stages) == set(event_sets), "incomplete worker timing stages")
    elapsed = {}
    for stage, events in event_sets.items():
        row = stages[stage]
        require(isinstance(row, dict) and set(row) == {"claim", "monotonicNs", "selectedBlock"}
                and row["claim"] == claim and isinstance(row["selectedBlock"], str)
                and fullmatch("[0-9a-f]{128}", row["selectedBlock"]), "invalid stage readback")
        clock = row["monotonicNs"]
        require(isinstance(clock, dict) and set(clock) == set(events), "incomplete stage event clock")
        ticks = [clock[event] for event in events]
        require(all(uint(tick) for tick in ticks)
                and all(start < end for start, end in zip(ticks, ticks[1:])), "invalid stage event order")
        elapsed[stage] = [(end - start + 999_999) // 1_000_000 for start, end in zip(ticks, ticks[1:])]
    require(len({row["selectedBlock"] for row in stages.values()}) == len(stages), "reused stage readback")
    producer, original_extra = elapsed["original"]
    replay, approval_extra = elapsed["approval"]
    final_extra, = elapsed["final"]
    costs = Costs(producer, replay, original_extra, approval_extra, final_extra)
    source = dict(run=record["schema"], targetSha256=target_sha256, captureSha256=evidence_sha256, claim=claim)
    return costs, source, workload, Measurement(observed_workload, costs, evidence_sha256)


def retained():
    from testnet12_tb1_cli_timing import smol_final_slots
    source = smol_final_slots()  # verifies producer, artifact and inventory/replay evidence
    mac = source["mac"]
    return Costs(mac["minerMs"], mac["replayMs"]), dict(
        model="SmolLM2-1.7B", positions=98, generatedTokens=2, contractProfile=None,
        run="offline Mac HEX64 producer and retained test-profile inventory/replay",
        scope="shortest saved job only; no end-to-end paid Job measurement",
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
    def __init__(self, costs, source, workload=None, measurement=None):
        require(workload is None or isinstance(workload, Workload), "invalid target workload")
        require(measurement is None or isinstance(measurement, Measurement), "invalid timing measurement")
        self.workload = workload
        self.measurement = measurement
        self.costs = costs
        self.source = source
        self.traces = {}
        self.paths = {}

    def observer(self, name, pattern):
        row = self.traces.setdefault(name, dict(checks=0, misses=Counter(), minima={}))
        lags = tuple(pattern)
        require(len(lags) == 6 and all(type(v) is int and v in (0, 1) for v in lags),
                "invalid historical lag pattern")
        paths = self.paths.setdefault(name, set())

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
            key = lags, generation
            require(0 <= generation < 6 and key not in paths, "duplicate or invalid historical path")
            paths.add(key)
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
        measured = self.measurement
        matched = (self.workload is not None and measured is not None
                   and measured.workload == self.workload and measured.costs == self.costs)
        return dict(costsMs=asdict(self.costs), source=self.source, traces=self.traces, unmeasured=missing,
                    fitsHistoricalLowerBound=passes,
                    fitsNumericProjection=passes if not missing else None,
                    fitsSuppliedBudget=passes if not missing and matched else None,
                    targetWorkload=asdict(self.workload) if self.workload else None,
                    measurement=asdict(measured) if measured else None, measurementMatchesTarget=matched,
                    publicTimingConfirmed=False, signingAuthorized=False, isolatedTiming="no measured header intervals")
