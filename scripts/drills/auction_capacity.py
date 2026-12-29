"""Exercise the native private v6 preflight. Synthetic policy, no DB, peers or keys."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from protected_claim_observation import require


def exercise(tool, folder):
    source = Path(__file__).with_name("tests") / "auction_capacity_synthetic.json"
    data = json.loads(source.read_bytes())
    market, release = data["market"], data["release"]
    limits = release["tx"]["market"]
    results = {}

    def pin(name, value):
        raw = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
        path = folder / name
        path.write_bytes(raw)
        return path, sha256(raw).hexdigest()

    def check(name, args, refusal=None):
        result = subprocess.run([tool, *args], cwd=folder, capture_output=True, timeout=30)
        if refusal is not None:
            require(result.returncode == 1 and not result.stdout and refusal in result.stderr.decode(),
                    "expected refusal without output for "+name)
        else:
            require(result.returncode == 0, "unexpected rejection for "+name)
        results[name] = dict(exit=result.returncode, reason=refusal)
        return result

    main = pin("market", market)
    tx = pin("tx", release)
    draft = json.loads(check("estimate", main).stdout)
    require("fits" not in draft and draft["predecessorChecked"] is False, "unbound estimate")
    report = json.loads(check("exact", [*main, "--limits", *pin("limits", limits)]).stdout)
    require(report["fits"] is True and len(report["axes"]) == 7, "missing capacity decision")
    for axis, pair in report["axes"].items():
        require(pair == dict(required=limits[axis], available=limits[axis], short=0), "wrong boundary")
        low = dict(limits)
        low[axis] -= 1
        result = check(axis, [*main, "--limits", *pin("low", low)], "insufficient or invalid")
        denied = json.loads(result.stderr.splitlines()[0])
        require(denied["fits"] is False and denied["axes"][axis]["short"] == 1, "wrong shortage")

    built = check("release", [*main, "--release", *tx])
    receipt = json.loads(built.stderr)
    require(json.loads(built.stdout) == dict(data, version=6) and receipt["fits"] is True
            and receipt["candidateSha256"] == sha256(built.stdout).hexdigest()
            and receipt["marketSha256"] == main[1] and receipt["comparisonSha256"] == tx[1]
            and receipt["publicDeployment"] is False and receipt["predecessorChecked"] is False,
            "unbound candidate")
    for name, changed, why in [
        ("clock", dict(market, activation_daa=11), "same provisional activation DAA"),
        ("legacy", dict(market, listing=None), "invalid v6 market"),
        ("mdc", dict(market, mdc=dict(market["mdc"], max_events=1)), "invalid v6 market"),
        ("native-cap", dict(market, max_orders=256), "invalid v6 market"),
        ("tx-cap", dict(market, max_orders=65), "insufficient or invalid"),
    ]:
        check(name, [*pin("change", changed), "--release", *tx], why)
    changed = dict(release, tx=dict(release["tx"], market=dict(limits, max_ram_bytes=limits["max_ram_bytes"]+1)))
    check("schedule", [*main, "--release", *pin("changed-release", changed)], "TX policy differs")
    # Relabelling this legacy schedule cannot opt it into either T13 contract.
    for version in (7, 8):
        changed = dict(release, minimal=dict(release["minimal"], version=version))
        check(f"legacy-as-v{version}", [*main, "--release", *pin("changed-release", changed)],
              "version, network, predecessor, activation or native clock binding")
    check("market-pin", [main[0], "0"*64, "--release", *tx], "SHA256 pin mismatch")
    check("release-pin", [*main, "--release", tx[0], "0"*64], "SHA256 pin mismatch")
    return dict(scope="synthetic v2 release and v6 market, no native parent or activation",
                fixtureSha256=sha256(source.read_bytes()).hexdigest(),
                toolSha256=sha256(tool.read_bytes()).hexdigest(), cases=results, capacity=receipt)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--tool", type=Path, required=True)
    opt = args.parse_args()
    with TemporaryDirectory() as tmp:
        print(json.dumps(exercise(opt.tool.resolve(strict=True), Path(tmp).resolve()), indent=2))
