"""Necessary conditions for the unsigned G1 trial family on repeated traces.

This is an exclusion test, not admission. It relaxes ROLE/VSS transport and
selection constraints. Its negative result applies only to this trial family
and replay model, never to an arbitrary future sequence of selected parents.
"""
from bisect import bisect_left
from itertools import accumulate
from pathlib import Path
from testnet12_tb1_generation_calendar import require, tb, g
from testnet12_tb1_ready_room import LOADS, stage_rates

SERVICE = 368
FINAL = 16
BLUE_STRIDE = 64  # bits per distinct EXEC offset; checked before packing
GAPS = range(7, 13)


class Trace:
    def __init__(self, steps):
        require(0 < len(steps) <= 1024 and all(1 <= tb.uint(b) <= 4 and tb.uint(d) <= 1 and type(k) is bool
                                             for b, d, k in steps), "unsupported clock trace")
        self.span = sum(d for _, d, _ in steps)
        self.width = sum(b for b, _, _ in steps)
        require(self.span and self.width <= self.span * 4, "unsupported trace span")
        # Pad both ends to include predecessor cuts and downstream duties.
        rows = steps * (3 + 220//self.span)
        blue = list(accumulate((b for b, _, _ in rows), initial=0))
        self.daa = list(accumulate((d for _, d, _ in rows), initial=0))
        self.rows = [(None, b, d, i) for i, (b, d) in enumerate(zip(blue, self.daa, strict=True))]
        self.busy = {i+1 for i, (_, _, k) in enumerate(rows) if k}
        require(all(y-x >= 3 for x, y in zip(self.daa, self.daa[7:])), "seven-edge Final bound does not apply")
        self.base = (1 + 20//self.span) * self.span
        self.rises = [bisect_left(self.daa, self.base+i) for i in range(self.span)]
        self.origins = [blue[i] for i in self.rises]
        self.results = []
        for i in self.rises:
            # A legal ROLE close is at most i-1. Its first freeze candidate
            # is max(close+4, i+1); the next empty slot wins. Relax the exact
            # close, but the two lag alternatives must share its freeze.
            choices = set()
            for first in (i+1, i+2, i+3):
                f = first
                while f in self.busy and f+3 < len(blue):
                    f += 1
                require(f+3 < len(blue), "unbounded ROLE occupancy")
                choices.add((blue[f+2]-blue[i], blue[f+3]-blue[i]))
            self.results.append(choices)

    def pairs(self, gap):
        """Every usable (EXEC, PANEL) close per release phase before applying VSS."""
        result = []
        for phase, i in enumerate(self.rises):
            e = self.base + phase
            p = e + gap
            # At least seven selected edges from PANEL release to Final:
            # freeze, two publication edges, observation, approval, child, Final.
            # Therefore EXEC close DAA >= p+3-FINAL even before occupancy.
            mask = 0
            for x in range(bisect_left(self.daa, p+3-FINAL), i):
                if x in self.busy:
                    continue
                for y in range(max(i+6, x+9), bisect_left(self.daa, p)):
                    if tb.original_intake_room(self.rows, x, y, e, e+7, occupied=self.busy, local_packets=True) is None:
                        continue
                    pub = tb.earliest_publication(self.rows, y, p, p+8, len(self.rows), occupied=self.busy)
                    final = tb.earliest_paid_final(self.rows, pub, occupied=self.busy)
                    if final is None or self.daa[final] > self.daa[x]+FINAL:
                        continue
                    distance = self.rows[y][1]-self.rows[x][1]
                    require(0 < distance < BLUE_STRIDE, "cut separation exceeds packing width")
                    mask |= 1 << (self.rows[x][1]*BLUE_STRIDE + distance)
            result.append(mask)
        return result

    def survivors(self, gap, separations, rounds):
        masks = self.pairs(gap)
        for delta in separations:
            possible = []
            for phase, origin in enumerate(self.origins):
                cycles, pos = divmod(phase+delta, self.span)
                # A bit now names the exact successor EXEC offset from the
                # prior result and the gap to PANEL. Results vary by trace.
                offset = cycles*self.width-origin
                mask = masks[pos]
                aligned = 0
                for a, b in self.results[phase]:
                    def translate(n):
                        shift = (offset-n)*BLUE_STRIDE
                        return mask << shift if shift >= 0 else mask >> -shift
                    aligned |= translate(a) & translate(b)
                possible.append(aligned)
            merged = 0
            for phase, mask in enumerate(possible):
                for k in range(1, rounds):
                    mask &= possible[(phase+SERVICE*k) % self.span]
                    if not mask:
                        break
                merged |= mask
            yield delta, merged


def exclude(data, *, rounds=5):
    """Intersect generations 2..6 even allowing each trace its best origin."""
    require(1 <= tb.uint(rounds) <= 5, "unsupported successor count")
    profile = g.preview.inputs()[2]
    rounds_ref = g.preview.window_rounds()
    require([(v["releaseFromDaa"], v["deadlineExclusiveDaa"]) for v in
             (rounds_ref[k] for k in g.PURPOSES)] == [(198, 205), (207, 215), (312, 344)], "different G1 windows")
    tb.reviewed_stage_policy(profile, tb.ADOPTED_STAGE_POLICY_ID, 3300)
    duty = tb.public_paid_duty(g.preview.RULES)
    require(duty and duty["court_clock"]["notice"]-duty["post_final"]["notice_width_daa"] == FINAL,
            "different paid Final bound")
    phases = profile["phases"]
    require(all(stage_rates(phases[k]) == [1]*4 for k in ("EXEC", "PANEL")), "different VSS rate")
    # Blue and DAA axis peaks add. One simultaneous EXEC/PANEL positive
    # stage pair would exceed the native compute partition at the ROLE peak.
    overlap = sum(min(row[0] for row in phases[k][1:5]) for k in ("EXEC", "PANEL"))
    overlap += sum(row[0] for row in phases["ROLE"][6:8])
    require(overlap > profile["partition"][0], "VSS overlap cannot be excluded")
    traces = {}
    for name, h in data["histories"].items():
        # A prior assignment's last Blue window has ended by ROLE publication.
        # With no foreign windows, shifting every successor cut together only
        # extends phase zero; later Blue overlaps and the DAA peak are unchanged.
        # Shift zero is thus the only possible first fit in this projection.
        require(not h["snapshot"]["rows"], "external reservations require full calendar replay")
        trace = Trace(h["steps"])
        start, child = h["snapshot"]["parent"], h["snapshot"]["child"]
        require(child["parent"] == start["block"]
                and [child["blue"]-start["blue"], child["daa"]-start["daa"]] == h["steps"][0][:2]
                and h["end"][1:3] == [start["blue"]+trace.width, start["daa"]+trace.span], "detached trace")
        traces[name] = trace
    require(set(traces) == {"registration", "allocation", "joined"}, "missing public clock")
    s2 = Trace([[1, 0, False], [1, 1, False]])
    vss = 2*sum(LOADS["independentMaxima"])
    # In every series a first cut after four bindings is >=6. Each
    # nonoverlapping stage run consumes actual selected edges, not Blue units.
    # The two necessary ranges fit inside one interval of at least vss edges.
    widths = {}
    for name, h in data["histories"].items():
        values = [b for b, _, _ in h["steps"]]
        extended = values * (2+vss//len(values))
        widths[name] = min(sum(extended[i:i+vss]) for i in range(len(values)))
    earliest = 6 + max(widths.values()) + 2  # one joint-ready edge before EXEC
    # On the alternating trace, both origins must close before the release.
    e_min = max(s2.daa[i+earliest]-s2.daa[i]+1 for i in (0, 1))
    delta_min = SERVICE + e_min - 312
    results = {}
    # PANEL cannot open until EXEC's seven DAA elapse. Even in the
    # absence of occupancy, p+3 <= e-1+16 gives gap <=12.
    for gap in GAPS:
        # ROLE opens no earlier than PANEL expiry. Search beyond the
        # feasible lower bound as well to quantify the separation deficit.
        cuts = range(SERVICE+1-312, SERVICE-gap-8+1)
        available = dict(s2.survivors(gap, cuts, rounds))
        counts = []
        for name in ("registration", "allocation", "joined"):
            common = {d: available[d] & mask for d, mask in traces[name].survivors(gap, available, rounds)
                      if available[d] & mask}
            counts.append(dict(trace=name, choices=len(common), maximum=max(common, default=None)))
            available = common
        results[str(gap)] = dict(intersections=counts, remaining=[d for d in available if d >= delta_min])
    maxima = [r["intersections"][-1]["maximum"] for r in results.values()]
    upper = max((m for m in maxima if m is not None), default=None)
    return dict(scope="G1_REPEATED_CLOCK_NECESSARY_CONDITIONS_ONLY",
                serviceDaa=SERVICE, originalFinalWidth=FINAL, roleLatestRelease=312,
                maximumSeparation=upper, deficit=None if upper is None else max(0, delta_min-upper),
                successors=rounds, vssEdges=vss, minimumBlueWidths=widths, earliestExecClose=earliest,
                minimumExecRelease=e_min, minimumSeparation=delta_min, overlapCompute=overlap,
                partitionCompute=profile["partition"][0], gaps=results,
                excluded=not any(r["remaining"] for r in results.values()), accepted=False, signingAuthorized=False)


if __name__ == "__main__":
    import argparse
    from testnet12_mad2_payments import canonical, document
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--successors", type=int, choices=range(1, 6), default=5)
    args = parser.parse_args()
    print(canonical(exclude(document(args.evidence.read_bytes()), rounds=args.successors)).decode())
