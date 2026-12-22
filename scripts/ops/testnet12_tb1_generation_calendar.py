"""Unsigned RC3 TB1 reservation projection. Never authorizes admission or a retry.

Inputs are the TB1 rows of a verified selected parent's table 212. This
models the six TB1 partition columns only. Native Court, shared winner
mass, custody and acceptance checks remain mandatory on the live parent.
"""
import struct
from collections import Counter
from functools import lru_cache

import testnet12_tb1_generation as g

tb, require = g.tb, g.require
ACTIVE = b"TB1/stage-capacity-active/v1"
RECORD = b"TB1/stage-capacity/v1/"
CASE = b"TB1/common-service-case/v1/"


def decode(profile, rows, parent):
    return list(decode_indexed(profile, rows, parent).values())


def decode_indexed(profile, rows, parent):
    """Accept only ordinary RC3 windows. Never interpret split/event rows as ordinary."""
    tb.reviewed_stage_policy(profile, tb.ADOPTED_STAGE_POLICY_ID, 3300)
    raw = rows.get(ACTIVE, bytes(4))
    require(len(raw) >= 4, "truncated active index")
    count = int.from_bytes(raw[:4], "little")
    require(count <= profile["maxOpenAssignments"] and len(raw) == 4 + 64*count, "bad reservation count")
    ids = [raw[i:i+64] for i in range(4, len(raw), 64)]
    require(ids == sorted(set(ids)), "invalid reservation order")
    result = {}
    for key in ids:
        record = rows.get(RECORD+key, b"")
        require(len(record) == 144+27*64 and record[:64] == key
                and record[64:128].hex() == tb.ADOPTED_STAGE_POLICY_ID, "missing or incompatible reservation")
        blue, daa = struct.unpack_from("<QQ", record, 128)
        require(blue <= parent["blue"] and daa <= parent["daa"], "future reservation")
        windows = list(struct.iter_unpack("<8Q", record[144:]))
        plan = {}
        for i, purpose in enumerate(g.PURPOSES):
            phases = windows[9*i:9*i+9]
            plan[purpose] = dict(vssAndFreezeBlue=[w[1]-1 for w in phases[:6]],
                                 releaseFromDaa=phases[6][0], deadlineExclusiveDaa=phases[6][1])
        axes = tb.assignment_windows(profile, dict(rounds=plan, evidenceUntilExclusive=windows[8][1]), blue, daa)
        expected = [w for i in range(3) for w in axes[0][6*i:6*i+6] + axes[1][3*i:3*i+3]]
        require(windows == [(lo, hi, *resources) for lo, hi, resources in expected], "noncanonical RC3 windows")
        if any(k.startswith(CASE+key) for k in rows):
            axes[1][:] = [(lo, 2**64 if i % 3 == 2 else hi, res) for i, (lo, hi, res) in enumerate(axes[1])]
        result[key] = axes
    return result


def active_resources(indexed, blue, daa):
    """Read the simultaneous slices at this point, retaining all ROLE and open-case stock."""
    phases = ("exchange", "complaint", "reveal", "consistency", "ready", "freeze",
              "release", "certificate", "retention")
    total = [0]*6
    active = []
    for key, (blue_windows, daa_windows) in indexed.items():
        for i, purpose in enumerate(g.PURPOSES):
            windows = blue_windows[6*i:6*i+6] + daa_windows[3*i:3*i+3]
            for stage, (lo, hi, vector) in zip(phases, windows, strict=True):
                if lo <= (blue if stage in phases[:6] else daa) < hi:
                    total = [x+y for x, y in zip(total, vector, strict=True)]
                    active.append(dict(assignment=key.hex(), purpose=purpose, stage=stage, resources=vector))
    return total, active


@lru_cache(maxsize=4096)
def peaks(windows):
    return tuple(tb.axis_peak(windows)) if windows else (0,)*6


def fits(profile, reservations, blue, daa):
    axes = [[], []]
    live = 0
    for reservation in reservations:
        active = False
        for dest, windows, now in zip(axes, reservation, (blue, daa), strict=True):
            for lo, hi, res in windows:
                if hi > now:
                    active = True
                    dest.append((max(0, lo-now), hi-now, tuple(res)))
        live += active
    if live > profile["maxOpenAssignments"]:
        return False
    b, d = (peaks(tuple(axis)) for axis in axes)
    return all(x+y <= n for x, y, n in zip(b, d, profile["partition"], strict=True))


class Projection:
    def __init__(self, profile, capture, retention):
        self.profile = profile
        self.parent = capture["parent"]
        require(capture["child"]["parent"] == self.parent["block"], "parent mismatch")
        self.initial = decode(profile, {bytes.fromhex(k): bytes.fromhex(v) for k, v in capture["rows"].items()}, self.parent)
        self.retention = tb.uint(retention)
        self.checked = Counter()
        self.passed = Counter()
        self.chosen = Counter()

    def open(self, rows, origin, rounds, service):
        require(list(rows[0][:3]) == [self.parent[k] for k in ("block", "blue", "daa")], "different history")
        self.blue, self.daa = rows[origin][1:3]
        self.service = service
        self.prior = self.initial.copy()
        return self.reserve(rounds, 0, (0, 0), commit=True)

    def reserve(self, rounds, generation, edge, *, commit=False):
        blue, daa = self.blue+edge[0], self.daa+edge[1]
        absolute = {k: dict(vssAndFreezeBlue=[self.blue+x for x in v["vssAndFreezeBlue"]],
                            releaseFromDaa=self.daa+v["releaseFromDaa"],
                            deadlineExclusiveDaa=self.daa+v["deadlineExclusiveDaa"]) for k, v in rounds.items()}
        end = tb.uint(self.daa+(generation+1)*self.service+self.retention)
        if any(blue >= r["vssAndFreezeBlue"][0] or daa >= r["releaseFromDaa"] for r in absolute.values()):
            return False
        axes = tb.assignment_windows(self.profile, dict(rounds=absolute, evidenceUntilExclusive=end), blue, daa)
        if not fits(self.profile, self.prior+[axes], blue, daa):
            return False
        if commit:
            self.prior.append(axes)
        return True

    def choose(self, rounds, generation, publication, maximum):
        # Explore all shifts for statistics, retain the first fit only. Future
        # occupancy, missing cuts and later refusals cannot change the choice.
        require(tb.uint(maximum, 8) <= 15, "shift above RFC bound")
        winner = None
        for shift in range(maximum+1):
            candidate = {k: dict(v, vssAndFreezeBlue=[x+shift for x in v["vssAndFreezeBlue"]])
                         for k, v in rounds.items()}
            self.checked[shift] += 1
            if self.reserve(candidate, generation, publication):
                self.passed[shift] += 1
                if winner is None:
                    winner = candidate
                    self.chosen[shift] += 1
        return winner

    def report(self):
        def counts(values):
            return {str(k): v for k, v in values.items()}
        return dict(checked=counts(self.checked), fits=counts(self.passed), chosen=counts(self.chosen),
                    initialAssignments=len(self.initial), nativeAdmissionConfirmed=False)


def capture(peer, block):
    """Verify the child commitment and preserve only the RC3 reservation subset."""
    from testnet12_public_fence_observe import selected, read_committed_court_rows

    child = selected(peer, block)
    state = read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
    parent = selected(peer, child["parent"])
    require(selected(peer, block) == child and peer.call("getBlock", dict(hash=block, includeTransactions=False))
            ["block"]["verboseData"]["isChainBlock"] is True, "changed reservation checkpoint")
    rows = {k.hex(): v.hex() for k, v in state.items() if k.startswith((b"TB1/stage-capacity", CASE))}
    return dict(child=child, parent=parent, table212Count=len(state), rows=rows)


def simulate(history, trial, identity, *, indexed, generations=4, role_result_lag=0, origins=None, report_origins=False,
             time_review=None):
    """Repeat one contiguous trace. The snapshot applies at the first parent only."""
    from testnet12_tb1_generation_candidate import unsigned_trial
    spec = dict(trial)
    spec.setdefault("service", 368)
    spec.setdefault("successor_windows", trial["windows"])
    report = unsigned_trial(identity, **spec, indexed=indexed)
    _, _, profile, _ = g.preview.inputs()
    cal = Projection(profile, history["snapshot"], 144)
    rows = [[history["snapshot"]["parent"][k] for k in ("block", "blue", "daa")] + [0]]
    occupied = []
    for blue, daa, busy in history["steps"]:
        rows.append([None, rows[-1][1]+tb.uint(blue), rows[-1][2]+tb.uint(daa), len(rows)])
        occupied.append(busy)
    child = history["snapshot"]["child"]
    require(len(rows) > 1 and rows[1][1:3] == [child["blue"], child["daa"]], "trace detached from checkpoint")
    initial = {name: dict(vssAndFreezeBlue=cuts, releaseFromDaa=lo, deadlineExclusiveDaa=hi)
               for name, cuts, (lo, hi) in zip(g.PURPOSES, trial["initial"], trial["windows"], strict=True)}
    rules = dict(prior_params=identity["params"], prior_schedule=identity["schedule"], genesis=identity["genesis"],
                 activation_daa=trial["activation"], blue_after_result=trial["successor"],
                 daa_after_start=spec["successor_windows"], max_shift=15)
    require(report["ruleId"] == g.rule_id(rules), "trial mismatch")
    if "end" in history:
        require(history["end"][1:3] == rows[-1][1:3], "history end changed")
    return g.replay(rows, occupied, initial, spec["service"], rules, profile, 16, calendar=cal, generations=generations,
                    header_deltas_ms=history.get("headerDeltasMs"), role_result_lag=role_result_lag,
                    origins=origins, report_origins=report_origins, time_review=time_review)


def mixed_role_delays(history, trial, identity, *, indexed):
    """Intersect identical starting phases over six handovers with 0/1 extra blocks each.

    A failed origin cannot re-enter under a later delay pattern. Each replay
    starts from the same reservation snapshot, never a prior replay's choices.
    """
    from itertools import product
    remaining = None
    checks = []
    for pattern in product((0, 1), repeat=6):
        report = simulate(history, trial, identity, indexed=indexed, generations=6,
                          role_result_lag=list(pattern), origins=remaining, report_origins=True)
        remaining = report["completedOrigins"]
        checks.append(dict(lags=list(pattern), tested=report["testedPhases"], surviving=len(remaining)))
        if not remaining:
            break
    return dict(phases=len(history["steps"]), completedOrigins=remaining, checks=checks,
                allPatternsChecked=len(checks) == 64, accepted=False)


if __name__ == "__main__":
    import argparse
    from pathlib import Path
    from testnet12_mad2_payments import canonical, document
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--generations", type=int, default=6, help="4 reproduces the original recorded evidence")
    parser.add_argument("--mixed-role-delays", action="store_true",
                        help="intersect the same starting phases under 0 or 1 extra ROLE block per generation")
    args = parser.parse_args()
    if args.mixed_role_delays and args.generations != 6:
        parser.error("--mixed-role-delays requires six generations")
    data = document(args.evidence.read_bytes())
    def replay_all(generations):
        return {name: {label: simulate(h, trial, data["identity"], indexed=data["indexed"], generations=generations)
                       for label, h in data["histories"].items()} for name, trial in data["trials"].items()}

    # Prior four-generation evidence stays reproducible even for a longer run.
    if "results" in data:
        require(canonical(replay_all(4)) == canonical(data["results"]), "historical replay changed")
    if args.mixed_role_delays:
        results = {name: {label: mixed_role_delays(h, trial, data["identity"], indexed=data["indexed"])
                          for label, h in data["histories"].items()} for name, trial in data["trials"].items()}
    else:
        results = data["results"] if args.generations == 4 and "results" in data else replay_all(args.generations)
    print(canonical(results).decode())
