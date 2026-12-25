"""Bounded unsigned G1 search over supplied clocks. No keys, reservations or live RPC."""
from bisect import bisect_left
from functools import lru_cache
from itertools import product
from pathlib import Path

import testnet12_tb1_generation_calendar as calendar
from testnet12_tb1_clock_limits import Trace, BLUE_STRIDE
from testnet12_tb1_generation_candidate import unsigned_trial, opening_requirements
from testnet12_mad2_payments import canonical, document

require = calendar.require
LABELS = ("registration", "allocation", "joined", "s2")
STEPS = (0, 48, 16, 16, 16)
MAX_SERVICES = 8
MAX_GROUPS = 4096
MAX_REPLAYS = 512
MAX_FILTERS = 512
MAX_INITIAL = 512


def moved(mask, offset):
    shift = offset * BLUE_STRIDE
    return mask << shift if shift >= 0 else mask >> -shift


def intersect(groups, *, both=False):
    """Exact common close pairs. Only the alternating clock requires both origins."""
    common = -1
    for label, choices in groups.items():
        combined = 0
        for mask in choices.values():
            combined |= mask
        if both and label == "s2":
            combined = choices.get(0, 0) & choices.get(1, 0)
        common &= combined
    while common > 0:
        bit = common & -common
        x, span = divmod(bit.bit_length()-1, BLUE_STRIDE)
        yield x, x+span, {label: [i for i, mask in choices.items() if mask & bit]
                          for label, choices in groups.items()}
        common ^= bit


class Clock:
    def __init__(self, history):
        self.history = history
        self.trace = Trace(history["steps"])
        require(not history["snapshot"]["rows"], "foreign reservations need a full shift search")
        base = [(None, 1, 1, 0)]
        for b, d, _ in history["steps"]:
            base.append((None, base[-1][1]+b, base[-1][2]+d, len(base)))
        rows, _, _ = calendar.g.repeat_scores(base, 368, 6)
        self.blue = [r[1] for r in rows]
        self.daa = [r[2] for r in rows]
        self.index = {score: i for i, score in enumerate(self.blue)}
        self.busy = {i for i in range(len(rows)) if history["steps"][(i-1) % len(history["steps"])][2]}
        self.masks = {gap: self.trace.pairs(gap) for gap in (7, 8, 9)}
        self.frames = lru_cache(maxsize=512)(self._frames)

    def recurring(self, service, delta, gap):
        # Search the subset where ROLE closes at least three selected edges
        # before release. Thus all phases use the earliest available freeze.
        t = self.trace
        masks = []
        for i, origin in enumerate(t.origins):
            cycles, phase = divmod(i+delta, t.span)
            offset = cycles*t.width - origin
            a, b = min(t.results[i])
            m = self.masks[gap][phase]
            masks.append(moved(m, offset-a) & moved(m, offset-b))
        common = {}
        for i, mask in enumerate(masks):
            for g in range(1, 5):
                mask &= masks[(i+g*service) % t.span]
                if not mask:
                    break
            if mask:
                common[i] = mask
        return common

    def initial(self, release, gap, role, phases):
        t = self.trace
        possible = {}
        for i in range(len(self.history["steps"])):
            if i not in self.busy and (self.daa[i]+role) % t.span in phases:
                cycles, phase = divmod(self.daa[i]+release, t.span)
                offset = (cycles-t.base//t.span)*t.width-self.blue[i]
                possible[i] = moved(self.masks[gap][phase], offset)
        return possible

    def _frames(self, origin, service, role):
        # All positions are observed or repeated edge indices. Never convert
        # a DAA interval into a guessed number of Blue slots.
        def frame(anchor, g):
            start = self.daa[origin]+service*g
            if not g:
                at = origin+1
                for _ in range(4):
                    at += 1
                    while at in self.busy:
                        at += 1
                lower = max(self.blue[at+1], self.blue[bisect_left(self.daa, start+16)]+2)
            else:
                at = bisect_left(self.daa, start)
                while at in self.busy:
                    at += 1
                lower = self.blue[at]+4
            upper = self.blue[bisect_left(self.daa, start+role)-3]
            return self, self.blue[anchor], lower-self.blue[anchor], upper-self.blue[anchor]
        frames = [frame(origin, 0)]
        for g in range(1, 6):
            at = bisect_left(self.daa, self.daa[origin]+(g-1)*service+role)+1
            while at in self.busy:
                at += 1
            frames.extend((frame(at+2, g), frame(at+3, g)))
        return frames


def arrange(frames, x, y, *, paid_spare=0):
    """Place disjoint VSS stages greedily, requiring every exact Blue cut."""
    require(type(paid_spare) is int and 0 <= paid_spare <= 3, "invalid VSS margin")
    start = max(8, max(lower for _, _, lower, _ in frames))
    end = min(upper for _, _, _, upper in frames)
    if end > 2048 or any(anchor+x not in clock.index or anchor+y not in clock.index for clock, anchor, _, _ in frames):
        return None

    def chain(at, spare=0):
        cuts = []
        for width in STEPS:
            at += width
            while at <= end and not all(
                anchor+at in clock.index and
                (not width or clock.index[anchor+at]-clock.index[anchor+cuts[-1]] >= width+spare)
                for clock, anchor, _, _ in frames
            ):
                at += 1
            if at > end:
                return None
            cuts.append(at)
        return cuts

    panel = chain(start, paid_spare)
    ex = panel and chain(panel[-1], paid_spare)
    if not ex or ex[-1] > x-2:
        return None
    if not all(any(i not in clock.busy for i in range(clock.index[anchor+ex[-1]]+1, clock.index[anchor+x]))
               for clock, anchor, _, _ in frames):
        return None
    role = chain(y+1)
    if role:
        for z in range(end, role[-1], -1):
            if all(anchor+z in clock.index for clock, anchor, _, _ in frames):
                return [ex+[x], panel+[y], role+[z]]
    return None


def histories(data):
    require(set(data["histories"]) == set(LABELS[:-1]), "missing recorded clock")
    seed = data["trials"]["early"]
    parent = dict(block=seed["anchor"], blue=seed["blue"], daa=seed["daa"])
    child = dict(parent=parent["block"], blue=parent["blue"]+1, daa=parent["daa"])
    return dict(data["histories"], s2=dict(snapshot=dict(parent=parent, child=child, rows={}),
                                           steps=[[1, 0, False], [1, 1, False]]))


def verify(data, trial, origins, budget, timing=None):
    """Rebuild immutable inputs and reservations on every mixed-delay path."""
    traces = histories(data)
    require(set(origins) == set(LABELS) and origins["s2"] == [0, 1]
            and all(len(origins[k]) == 1 for k in LABELS[:-1]), "require one fixed origin and both S2 phases")
    report = unsigned_trial(data["identity"], **trial, indexed=data["indexed"])
    margins = {}
    review = None
    if timing is not None:
        from testnet12_tb1_service_time import Review
        review = Review(*timing)
    for name, history in traces.items():
        for pattern in product((0, 1), repeat=6):
            require(budget["replays"] < MAX_REPLAYS, "replay limit")
            budget["replays"] += 1
            result = calendar.simulate(history, trial, data["identity"], indexed=data["indexed"],
                                       generations=6, origins=origins[name], role_result_lag=list(pattern),
                                       time_review=review.observer(name, pattern) if review and name != "s2" else None)
            if result["completedOrigins"] != origins[name]:
                return None
            if name != "s2":
                margin = min(result["minIntakeMs"])
                margins[name] = min(margins.get(name, margin), margin)
    return dict(requirements=opening_requirements(report, trial["service"]), timeBudget=review.report() if review else None, ruleId=report["ruleId"], rolePolicy=report["rolePolicy"],
                dutyAssignment=report["dutyAssignment"], reviewPacketSha256=report["reviewPacketSha256"],
                minIntakeMs=margins, patternsPerTrace=64)


def search(data, services=(316, 237, 368), *, split=False, max_groups=MAX_GROUPS, timing=None):
    require(0 < len(services) <= MAX_SERVICES and all(200 <= calendar.tb.uint(n) <= 368 for n in services)
            and 0 < calendar.tb.uint(max_groups) <= MAX_GROUPS, "invalid search budget")
    clocks = {name: Clock(h) for name, h in histories(data).items()}
    budget = dict(groups=0, replays=0, filters=0, initial=0)
    report = dict(budget=budget, signingAuthorized=False, accepted=False, publicTimingConfirmed=False,
                  nativeAdmissionConfirmed=False, candidate=None)
    for service in services:
        role = min(312, service-32)
        for gap in (8, 7, 9):
            for delta in range(170, 139, -1):
                if budget["filters"] >= MAX_FILTERS:
                    return dict(report, stop="filters")
                budget["filters"] += 1
                release = delta-service+role
                if not 104 <= release <= 198 or release+gap+8 > role:
                    continue
                phases = {name: clock.recurring(service, delta, gap) for name, clock in clocks.items()}
                for x, y, eligible in intersect(phases):
                    for first in ((release+1, release-1) if split else (release,)):
                        if first > 198 or first+gap+8 > role:
                            continue
                        if budget["initial"] >= MAX_INITIAL:
                            return dict(report, stop="initial")
                        budget["initial"] += 1
                        starts = {k: clock.initial(first, gap, role, eligible[k]) for k, clock in clocks.items()}
                        for i, j, valid in intersect(starts, both=True):
                            for points in product(*(valid[k] for k in LABELS[:-1])):
                                if budget["groups"] >= max_groups or budget["replays"]+256 > MAX_REPLAYS:
                                    return dict(report, stop="groups" if budget["groups"] >= max_groups else "replays")
                                budget["groups"] += 1
                                origins = {k: [n] for k, n in zip(LABELS[:-1], points, strict=True)}
                                origins["s2"] = [0, 1]
                                groups = [clocks[k].frames(n, service, role) for k in LABELS for n in origins[k]]
                                initial = arrange([group[0] for group in groups], i, j)
                                if not initial:
                                    continue
                                successor = arrange([row for group in groups for row in group[1:]], x, y)
                                if not successor:
                                    continue

                                def windows(e):
                                    return [[e, e+7], [e+gap, e+gap+8], [role, role+32]]
                                trial = dict(data["trials"]["early"], initial=initial, successor=successor,
                                             windows=windows(first), successor_windows=windows(release), service=service)
                                verified = verify(data, trial, origins, budget, timing)
                                if verified:
                                    return dict(report, stop="witness", candidate=trial, origins=origins, verification=verified)
    return dict(report, stop="subset_exhausted")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--split", action="store_true")
    parser.add_argument("--services", type=int, nargs="+", default=(316, 237, 368))
    parser.add_argument("--budget-ms", type=int, nargs=5,
                        metavar=("PRODUCER", "INVENTORY_REPLAY", "ORIGINAL_EXTRA", "APPROVAL_EXTRA", "FINAL_EXTRA"),
                        help="offline sensitivity only; include authentication, transport and signer overheads")
    parser.add_argument("--timing-target", nargs=2, metavar=("PATH", "SHA256"),
                        help="intended Job workload and independently reviewed SHA256")
    parser.add_argument("--timing-capture", nargs=2, metavar=("PATH", "SHA256"),
                        help="ordinary worker event capture and independently reviewed SHA256")
    parser.add_argument("--require-budget", action="store_true",
                        help="exit 2 for no witness, incomplete costs or a historical deadline miss")
    args = parser.parse_args()
    from testnet12_tb1_service_time import Costs, pinned_timing, retained
    if bool(args.timing_target) != bool(args.timing_capture) or (args.timing_target and args.budget_ms):
        parser.error("supply target and capture together, or supply numeric sensitivity")
    if args.timing_target:
        target, target_sha = args.timing_target
        capture, capture_sha = args.timing_capture
        try:
            timing = pinned_timing(Path(target), target_sha, Path(capture), capture_sha)
        except (OSError, TypeError, ValueError) as exc:
            parser.error(str(exc))
    elif args.budget_ms:
        timing = Costs(*args.budget_ms), dict(run="operator sensitivity, not measured")
    else:
        timing = retained()
    result = search(document(args.evidence.read_bytes()), args.services, split=args.split, timing=timing)
    print(canonical(result).decode())
    if args.require_budget and (result["candidate"] is None
                                or result["verification"]["timeBudget"]["fitsSuppliedBudget"] is not True):
        raise SystemExit(2)
