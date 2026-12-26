"""Replay selected ordinary block costs and compare TB1 co-packing hypotheses only."""
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys

from testnet12_tb1_native_preview import E, MODES, inputs, read, recovery, require, schedule
from testnet12_tb1_successor_trace import capture, digest
from testnet12_public_capacity import BLOCK_LIMIT, COURT, SEND, TB1, complete_daa_windows, natural


def measure_section(bodies, profile, meter, evidence, *, verify=None):
    ids = sorted(bodies)
    packet = b"".join(json.dumps(bodies[k], separators=(",", ":")).encode()+b"\n" for k in ids)
    output = subprocess.check_output([str(meter), str(profile)], input=packet).splitlines()
    shapes = json.loads(output[0])
    require(shapes == dict(limit=BLOCK_LIMIT[0], court=list(COURT), send=list(SEND), base=[18201, 29964]),
            "unexpected native T12 shapes")
    for key, line in zip(ids, output[1:], strict=True):
        row = json.loads(line)
        require(key == row["block"] and bodies[key]["header"]["daaScore"] == row["daa"]
                and [t[0] for t in row["txs"]] == bodies[key]["verboseData"]["transactionIds"][1:]
                and evidence.setdefault(key, row) == row, "wrong mass source")
        if verify is not None:
            verify(bodies[key], row)


def measure(pages, extension, binary, profile, meter, *, verify=None):
    pin = read(E/"tb1-successor-trace-361.json")
    require(sha256(profile.read_bytes()).hexdigest() == pin["profileSha256"], "wrong T12 profile")
    evidence = {}

    def observe(bodies):
        measure_section(bodies, profile, meter, evidence, verify=verify)

    trace, _, checked, _ = capture(pages, extension, binary, observe=observe)
    require(digest(trace) == pin["traceSha256"] and digest(checked) == pin["checkedSha256"]
            and checked.keys() == evidence.keys(), "wrong verified trace")
    return trace, evidence


FIELDS = ("computeMass", "transientMass")


def costs(row):
    require(row["court"] == [34000, 34000] and row["transport"] is False, "different Court profile")
    require(natural(row["lifecycle"]) <= len(row["txs"]), "wrong lifecycle count")
    total = [0, 0, 0]
    for _, stored, compute, transient, selector in row["txs"]:
        require(natural(selector) == max(natural(stored), natural(compute), natural(transient)), "wrong selector mass")
        total = [a+b for a, b in zip(total, (compute, transient, selector), strict=True)]
    require(all(v <= limit for v, limit in zip(total[:2], BLOCK_LIMIT, strict=True)), "block exceeds Mass")
    return total


def co_pack(trace, values, reserved):
    """Compare each non-contextual column and, separately, the selector sum. No refunds for historic traffic."""
    room = [n-v for n, v in zip(BLOCK_LIMIT, reserved, strict=True)]
    column_fit = [c <= room[0] and t <= room[1] for c, t, _ in values]
    # The scenario's standard carriers are transient-dominated with low storage Mass.
    fits = [ok and v[2] <= room[1] for v, ok in zip(values, column_fit, strict=True)]
    windows = complete_daa_windows([(row[2], None, None) for row in reversed(trace)], fits[::-1])
    return dict(emptyResidual=room, columnFit=sum(column_fit), selectorFit=sum(fits),
                windows42Daa=dict(count=len(windows), minimum=min(windows, default=None), maximum=max(windows, default=None)))


def initial(trace, loads, lifecycle, proposal, report, protected, origin_blue):
    """At each observed candidate, place recovery then leave a selected child for parent-state visibility."""
    recovery_load, = [r["minimum"] for r in report["daaWindows"] if r["stage"] == "recovery"]
    key = recovery.carrier_load(1, report["fourOperationalKeyBindings"]["payloadBytesPerRecord"])
    first = min(r["vssAndFreezeBlue"][0] for r in proposal["rounds"].values())
    # Translate relative to the trial template, keeping its exclusive deadlines.
    lead = first - origin_blue
    expiry = proposal["deadlineExclusiveDaa"] - proposal["validFromDaa"]
    service = proposal["serviceUntilExclusive"] - proposal["validFromDaa"]
    def fits(row, cost):
        return all(
            row[i]+protected[i]+cost[k] <= BLOCK_LIMIT[i] for i, k in enumerate(FIELDS)
        ) and row[2]+protected[1]+cost["transientMass"] <= BLOCK_LIMIT[1]
    result = Counter()
    for start, (_, blue, daa, _) in enumerate(trace):
        if trace[-1][1] < blue + lead and trace[-1][2] < daa + service:
            result["incomplete"] += 1
            continue
        count, earliest = 0, start
        for j in range(start, len(trace)):
            _, b, d, _ = trace[j]
            if b >= blue+lead or d >= daa+service or (count == 0 and (d >= daa+expiry or b+5 >= blue+lead)):
                break
            if j < earliest or lifecycle[j] or not fits(loads[j], recovery_load if count == 0 else key):
                continue
            earliest = j + (2 if count == 0 else 1)
            count += 1
            if count == 5:
                break
        result["allFive" if count == 5 else "noRecovery" if not count else "missingKey"] += 1
    return dict(result)


def analyze(trace, evidence):
    return packing(trace, evidence, read(E/"tb1-native-preview-362.json"), MODES,
                   "tb1-native-preview-362.json", "tb1-successor-trace-361.json")


def packing(trace, evidence, preview, modes, trial, source):
    require(all(0 < b[1]-a[1] and 0 <= b[2]-a[2] <= 1 for a, b in zip(trace, trace[1:])), "incomplete DAA sequence")
    paid = {h: costs(r) for h, r in evidence.items()}
    values = [paid[h] for h, *_ in trace]
    lifecycle = [evidence[h]["lifecycle"] for h, *_ in trace]
    _, seats, profile, trials = inputs()
    require(preview["previewOnly"] is True and not preview["adopted"], "expected diagnostic trial")
    partition = profile["partition"][:2]
    scenarios = []
    for court, sends in [(1, 1), (1, 2), (1, 3), (2, 0)]:
        protected = [court*c+sends*s for c, s in zip(COURT, SEND, strict=True)]
        def pack(tb1):
            return co_pack(trace, values, [x+y for x, y in zip(protected, tb1, strict=True)])
        outcome = dict(court=court, sends=sends, protected=protected, partition=pack(partition), single=pack(TB1))
        scenarios.append(outcome)
        if min(outcome["partition"]["emptyResidual"]) < 0:
            continue
        external = recovery.external_mass_review(profile, protected)
        require(list(external["margin"].values()) == outcome["partition"]["emptyResidual"], "wrong external mass")
        outcome["initial"] = {}
        for name in modes:
            proposal, _, _ = schedule(name, preview["stableAnchor"], preview["candidate"], seats, trials)
            report = recovery.capacity_review(proposal, short_freeze=True, authenticated_handover=True, protected_mass=protected)
            require(tuple(report["publicTransportCalendar"][k]["required"] for k in FIELDS) == TB1,
                    "different TB1 stage bounds")
            outcome["initial"][name] = dict(
                stageFit=all(row["fitsIndividually"] for row in report["publicPreparationRoom"]["stages"]),
                minimumBlocks=report["initialCarrierPacking"]["minimumBlocks"]["threeSignatures"],
                # Court headroom is unused on these five blocks. A Court lifecycle
                # transaction would exclude the setup action regardless of Mass.
                exclusiveSlots=initial(trace, values, lifecycle, proposal, report, protected, preview["candidate"]["blue"]))
    return dict(bodies=len(evidence), selected=len(trace), firstDaa=trace[0][2], lastDaa=trace[-1][2],
                txOccurrences=sum(len(r["txs"]) for r in evidence.values()), selectedOccurrences=sum(len(evidence[h]["txs"]) for h,*_ in trace),
                selectedNonempty=sum(v[2] > 0 for v in values), selectedLifecycleBlocks=sum(bool(n) for n in lifecycle), maxSelected=list(map(max, zip(*values))),
                bodyMassSha256=digest(evidence), trial=trial, source=source,
                partition=partition, single=TB1, scenarios=scenarios, protectedMassAdopted=False,
                scope="Historical co-packing only. One-input standard shapes, low storage cost. Both Court byte budgets "
                      "are 34000. Their simultaneous use is a sensitivity case. No admission, queue or deadline guarantee. "
                      "Initial trials reserve unused Court space and exclude every existing lifecycle transaction "
                      "from the five setup positions. The Court carrier cannot share these positions. "
                      "Trials use candidate-relative clocks and a selected child gap. They do not model VSS exchange, "
                      "valid signatures, selected transaction conflicts, future cuts or service. No signing input.")


if __name__ == "__main__":
    paths = list(map(Path, sys.argv[1:]))
    result = analyze(*measure(*paths))
    result["meterSha256"] = sha256(paths[-1].read_bytes()).hexdigest()
    print(json.dumps(result, sort_keys=True, indent=2))
