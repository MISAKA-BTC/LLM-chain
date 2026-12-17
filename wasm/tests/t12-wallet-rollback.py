"""Offline Chrome replay using the same driver as Node and the T12-024 browser sandbox.

python3 wasm/tests/t12-wallet-rollback.py E/age34 B/ab1f886e1
node wasm/tests/t12-wallet-rollback.cjs E/age34 B/ab1f886e1/nodejs-sdk
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import runpy
import shutil
import subprocess

# Load only the adjacent trusted test harness. Never import the external audit scripts.
browser = runpy.run_path(str(Path(__file__).with_name("t12-unsigned-browser.py")))
require = browser["require"]


def inputs(root):
    manifest = (root / "sdk.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == "57eae66629f2dae9e8f73c6380926c55260b0f8a04bf8727cd3ce7794ef6c70f")
    pins = {name: pin for pin, name in (line.split() for line in manifest.decode().splitlines())}

    def read(name):
        raw = (root / name).read_bytes()
        require(sha256(raw).hexdigest() == pins[name])
        return json.loads(raw)

    rows = read("d/inputs.json")
    reference = read("sdk-check.json")["rows"]
    require(len(rows) == len(reference) == 3)
    for i, (row, baseline) in enumerate(zip(rows, reference)):
        point, entry = row["outpoint"], row["utxoEntry"]
        require(set(row) == {"address", "outpoint", "utxoEntry"})
        require(entry["isCoinbase"] is False and entry["blockDaaScore"] == 30623)
        require(baseline["outpoint"] == point["transactionId"] + ":" + str(point["index"]))
        require(0 < entry["amount"] == baseline["amount"] < 2**53)
        prior, = [r for r in read(f"d/{i}.json")["rows"] if r["age"] == 99]
        require(prior["view"]["balance"] == ["0", str(entry["amount"]), "0"])
        require(any(s["next"] == 99 and s["view"]["m"] == 1 and s["view"]["balance"][0] == str(entry["amount"])
                    for s in prior["steps"]))
    # Only the public inputs reach the private origin. No audit metadata is served.
    return json.dumps(rows).encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("age34", type=Path)
    parser.add_argument("bindings", type=Path)
    parser.add_argument("--chrome", default=shutil.which("google-chrome") or shutil.which("chromium")
                        or "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    args = parser.parse_args()
    data = inputs(args.age34)
    driver = Path(__file__).with_suffix(".cjs").read_bytes()
    targets = {name: tuple((args.bindings / name / f).read_bytes() for f in ("kaspa.js", "kaspa_bg.wasm"))
               for name in ("web-core", "web-sdk")}
    require(targets["web-core"][1] != targets["web-sdk"][1])
    stages = ("fixtures", "connect", "initial-99", "timeout", "clear-99", "clear-100",
              "reserved-99", "reserved-100", "unknown-99", "unknown-100")
    stages += tuple(f"{stage}-mismatches-{n}" for stage in stages for n in (1, 2, 3))
    results = []
    for target, assets in targets.items():
        try:
            status = browser["compare"](args.chrome, assets, data, driver, success="pass:3:34:21", extra_stages=stages)
        except subprocess.TimeoutExpired:
            status = "timeout"
        except Exception:
            status = "runner"
        row = dict(target=target, status=status)
        if status == "pass":
            row.update(outputs=3, notifications=34, invalidated=21, lockModes=["clear", "unknown", "reserved", "clear"])
        results.append(row)
    print(json.dumps(dict(results=results)))
    return 0 if all(r["status"] == "pass" for r in results) else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception:
        print('{"status":"input-or-runner-error"}')
        raise SystemExit(1) from None
