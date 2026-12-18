"""Negative checks for a private copy of the recorded three-peer observations."""
import gzip
import json
from pathlib import Path
import sys

from testnet12_registration_routes import replay


def exercise(views, samples):
    reference = replay(views, samples)
    checks = []
    def rejected(name, rows, key, value):
        saved = [r[key] for r in rows]
        try:
            for row in rows:
                row[key] = value
            replay(views, samples)
        except ValueError:
            checks.append(name)
        else:
            raise AssertionError(name)
        finally:
            for row, original in zip(rows, saved, strict=True):
                row[key] = original

    rejected("peer", [samples[1]], "who", samples[0]["who"])
    rejected("branch", [samples[-1]["child"]["verboseData"]], "isChainBlock", False)
    rejected("wrong child", [s["child"]["header"] for s in samples], "blueScore", 129697)
    rejected("wrong tip", [v["result"]["point"] for v in views], "block", "01"*64)
    for field in ("publicKeyDigestSha256", "activeBondSha256"):
        rejected(field, [v["result"]["registrant"] for v in views], field, "01"*32)
    for collection in ("bonds", "classes", "kernel-aux-v32"):
        records = [s["proofs"][collection] for s in samples]
        rejected(collection+" unavailable", records, "available", False)
        rejected(collection+" changed", [r["rows"][0] for r in records], "value", [0])
    assert replay(views, samples) == reference and len(checks) == 12
    return checks


if __name__ == "__main__":
    with gzip.open(sys.argv[2]) as stream:
        print(json.dumps(exercise(json.loads(Path(sys.argv[1]).read_bytes()), json.load(stream))))
