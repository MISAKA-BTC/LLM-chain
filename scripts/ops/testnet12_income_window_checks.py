"""Exercise the offline auditor on three independent T12 carriage files and saved RPC replies."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from testnet12_income_window import reconcile, require, unique_object


def verify(binary, profile, folder, readers, detail):
    def load(p):
        return json.loads(p.read_bytes(), object_pairs_hook=unique_object)

    paths = sorted(folder.glob("car*.bin"))
    require(len(paths) in (3, 4), "wrong source count")
    base = folder/"native.json"

    def run(meta=base, copies=paths):
        return subprocess.run([binary, profile, meta, *copies], capture_output=True, timeout=30)

    good = run()
    good.check_returncode()
    audit = json.loads(good.stdout, object_pairs_hook=unique_object)
    source, clocks = load(readers), load(detail)
    result = reconcile(audit, source, clocks)
    rejected = []
    with TemporaryDirectory() as tmp:
        path = Path(tmp)/"changed.bin"
        body = bytearray(paths[-1].read_bytes())
        body[len(body)//2] ^= 1
        path.write_bytes(body)
        require(run(copies=[*paths[:-1],path]).returncode != 0, "accepted changed carriage")
        rejected.append("carriage")
        meta = load(base)
        for label, change in (("header", {"daaScore": 1}), ("child", {"hash": "55"*64}),
                              ("carriage", {"root": "99"*64})):
            path.write_text(json.dumps(dict(meta, **{label:meta[label] | change})))
            require(run(path).returncode != 0, "accepted changed "+label)
            rejected.append("changed "+label)
        for k in ("rows", "claims"):
            require(len(audit[k]) > 1, "missing rows")
    for field, value in (("halted", False), ("rowsTotal", 0), ("maturingSompi", "0"),
                         ("nextAfter", "next"), ("lockLiveRows", 1), ("movedSompi", "1")):
        changed = deepcopy(source)
        for r in changed:
            r["vest"]["native"][field] = value
        reject(field, rejected, audit, changed, clocks)
    for field, value in (("v4FinalTicksThisClockUnderCurrentRules", True), ("settledAnchors", 0),
                         ("currentHold", None), ("recheckAtAward", False)):
        bad = deepcopy(audit)
        bad["awardAudit"]["immediateAwardClock"][field] = value
        reject(field, rejected, bad, source, clocks)
    for field, value in (("lastRetainedAnchorDaa", audit["daa"]), ("pastBothBoundsAndHalted", 43),
                         ("deferredAwardConfigured", True), ("maturitySweepAtCandidate", True),
                         ("calendarErrors", {}), ("serviceDaa", 361), ("inclusion", 360)):
        bad = deepcopy(audit)
        bad["awardAudit"][field] = value
        reject(field, rejected, bad, source, clocks)
    for name in ("one reader", "wrong root", "crossed payee", "different claim", "inflated seat",
                 "duplicate reservation", "wrong window", "missing release", "wrong original retention"):
        a, rows, d = deepcopy((audit, source, clocks))
        if name == "one reader":
            rows[-1]["bond"]["withdrawalHeld"] = False
        elif name == "duplicate reservation":
            a["rows"][1] = a["rows"][0]
        elif name == "wrong window":
            a["windowAfterReleaseOnly"] += 1
        elif name == "missing release":
            a["rows"][0]["releaseIndexed"] = False
        elif name == "wrong original retention":
            doc = next(iter(d["raw"].values()))
            view = json.loads(doc["viewJson"])
            view["courtClocks"]["traceRetentionDaa"] += 1
            doc["viewJson"] = json.dumps(view)
        else:
            for r in rows:
                row = r["vest"]["native"]["rows"][0]
                if name == "wrong root":
                    r["vest"]["stateRoot"] = "55"*64
                elif name == "crossed payee":
                    row["legs"][0]["payeeBond"] = "55"*64+":1"
                elif name == "different claim":
                    row["claimId"] = "aa"*64
                elif name == "inflated seat":
                    row["legs"][0]["sompi"] += 1
                    row["legsSompi"] += 1
        reject(name, rejected, a, rows, d)
    return dict(result=result, rejected=rejected, files={p.name:sha256(p.read_bytes()).hexdigest()
                                                       for p in (binary, profile, base, readers, detail)})


def reject(name, rejected, *args):
    try:
        reconcile(*args)
    except ValueError:
        rejected.append(name)
    else:
        raise ValueError("accepted "+name)


if __name__ == "__main__":
    print(json.dumps(verify(*map(Path, sys.argv[1:])), sort_keys=True))
