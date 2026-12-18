"""Read-only T12 native audit input. Supply one open RPC connection per peer."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path
import json
import subprocess
from tempfile import TemporaryDirectory
from hashlib import sha256

from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import identity, selected
from testnet12_public_fence_observe import admission_read
from testnet12_public_fence_preflight import IDENTITY, require, uint
from testnet12_mad2_handoff import same

REFERENCE = Path(__file__).resolve().parents[2] / "docs/evidence/palw/devnet-seven-1216/registry.json"


def capture(clients, out):
    """Use a new private directory for each attempt. Preserve incomplete captures."""
    require(len(clients) in (3, 4), "expected three or four observers")
    return _capture(clients, out, IDENTITY, None, None)


def capture_rc3(clients, out, expected, original, profile, release):
    """Require all four deployment generations and the dedicated first-registration crossing."""
    from testnet12_tb1_rc3 import pins
    network, stage = pins(original, profile, release)
    require(len(clients) == len(expected) == 4 and len({r["peer"] for r in expected}) == 4
            and all(r["peer"] and uint(r["importEpoch"]) and all(r[k] == v for k, v in network.items())
                    for r in expected), "expected four RC3 service generations")
    return _capture(clients, out, network, expected, stage)


def _capture(clients, out, network, expected, stage):
    out.mkdir(mode=0o700)
    models = sorted(c["classId"] for c in json.loads(REFERENCE.read_bytes())["classes"])
    require(len(set(models)) == len(models) == 7, "invalid reference")

    def sample(pair):
        i, rpc = pair
        who = identity(rpc)
        require(all(who[k] == v for k, v in network.items()), "different profile")
        if expected is not None:
            from testnet12_mad2_follow import crossing
            require(same(who, expected[i]), "changed RC3 service")
            crossed = crossing(rpc, stage)
        root = admission_read(rpc, "")
        rows = [admission_read(rpc, model, binding=stage is not None) for model in models]
        require(all(same({k: row[k] for k in root}, root) for row in rows), "moved model view")
        child = selected(rpc, root["selectedBlock"])
        parent = selected(rpc, child["parent"])
        headers = [rpc.call("getBlock", dict(hash=x["block"], includeTransactions=False))["block"]["header"]
                   for x in (parent, child)]
        with (out / f"car{i}.bin").open("xb") as stream:
            car = pinned_carriage(rpc, child["block"], stream)
        require(car["parent"] == parent["block"] and car["root"] == child["palwCommitment"],
                "carriage does not match selected pair")
        if stage is not None:
            require(same(crossed, crossing(rpc, stage)) and parent["daa"] >= crossed["daa"]
                    and parent["blue"] >= crossed["blue"], "changed RC3 crossing or pre-crossing parent")
        require(selected(rpc, child["block"]) == child and same(admission_read(rpc, ""), root)
                and same(identity(rpc), who), "changed identity, import or selected point")
        return who, dict(parent=parent, child=child, headers=headers, carriage=car, root=root,
                         models=[r["model"] for r in rows])

    with ThreadPoolExecutor(len(clients)) as pool:
        pairs = list(pool.map(sample, enumerate(clients)))
    require(len({who["peer"] for who, _ in pairs}) == len(clients), "duplicate peer")
    require(all(same(row, pairs[0][1]) for _, row in pairs), "inconsistent observers")
    data = dict(pairs[0][1], identities=[who for who, _ in pairs], time=datetime.now(timezone.utc).isoformat())
    with (out / "data.json").open("x") as f:
        json.dump(data, f, allow_nan=False)


def verify(binary, profile, out, *, negatives=False):
    """Validate the captured state. A negative case has to fail inside the native verifier."""
    data = out / "data.json"
    cars = sorted(out.glob("car*.bin"))
    base = [binary, profile, data, *cars]
    passed = subprocess.check_output(base, timeout=90)
    result = json.loads(passed)
    require(result["peers"] == len(cars), "observer count mismatch")
    if not negatives:
        return result
    failures = []
    with TemporaryDirectory() as scratch:
        tmp = Path(scratch)

        def reject(name, args):
            p = subprocess.run(args, capture_output=True, timeout=90)
            require(p.returncode == 101 and b"panicked at" in p.stderr and not p.stdout, name)
            failures.append(name)

        mutations = [
            (("headers", 1, "daaScore"), 0), (("parent", "block"), "00"*64),
            (("child", "parent"), "00"*64), (("carriage", "root"), "00"*64),
            (("carriage", "bytes"), 1), (("identities", 0, "params"), "00"*32),
            (("identities", 0, "peer"), json.loads(data.read_bytes())["identities"][1]["peer"]),
            (("models", 0, "miningAuthorized"), True), (("models", 1, "model"), "00"*64),
            (("root", "authorityEnrolled"), True), (("root", "selectedDaa"), 0),
        ]
        if "firstEnrollment" in result:
            mutations += [(("models", 0, key), "invalid") for key in (
                "registeredTirInventoryRoot", "activeContainerRegistrantBond", "containerBinding")]
            short = json.loads(data.read_bytes())
            short["identities"].pop()
            meta = tmp / "three.json"
            meta.write_text(json.dumps(short))
            reject("three RC3 peers", [binary, profile, meta, *cars[:-1]])
        for path, value in mutations:
            changed = json.loads(data.read_bytes())
            obj = changed
            for key in path[:-1]:
                obj = obj[key]
            obj[path[-1]] = value
            meta = tmp / "changed.json"
            meta.write_text(json.dumps(changed))
            reject(".".join(map(str, path)), [binary, profile, meta, *cars])
        reject("missing carriage", base[:-1])
        wrong = tmp / "profile.json"
        wrong.write_bytes(profile.read_bytes() + b" ")
        reject("profile", [binary, wrong, data, *cars])
        damaged = tmp / "damaged.bin"
        damaged.write_bytes(cars[0].read_bytes()[:-1])
        reject("short body", [*base[:-1], damaged])
        changed = json.loads(data.read_bytes())
        body = bytearray(cars[0].read_bytes())
        body[-1] ^= 1
        damaged.write_bytes(body)
        changed["carriage"]["sha256"] = sha256(body).hexdigest()
        meta.write_text(json.dumps(changed))
        reject("damaged body with matching digest", [binary, profile, meta, *([damaged]*len(cars))])
    return dict(result=result, rejected=failures)
