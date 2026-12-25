"""Read-only T12 native audit input. Supply one open RPC connection per peer."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path
import json
import subprocess
from tempfile import TemporaryDirectory
from hashlib import blake2b, sha256

from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import identity, selected
from testnet12_public_fence_observe import admission_read
from testnet12_public_fence_preflight import IDENTITY, digest64, require, uint, validate_model_ids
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


def check_paid_cli(snapshot, audit, requested, reports):
    """Compare all seven Borsh CLI reads to the same native JSON RPC replay.

    The caller authenticates the four RPC connections and pins their generations
    around capture. Reports are keyed by the corresponding node peer ID. No
    comparison result authorizes a Job, an enrollment or a model decision.
    """
    validate_model_ids(requested)
    peers = [item["peer"] for item in snapshot["identities"]]
    require(uint(audit["peers"]) and len(peers) == len(set(peers)) == audit["peers"] == 4 and all(peers)
            and isinstance(reports, dict) and set(reports) == set(peers), "wrong paid review peers")
    require(all(same(snapshot[k], audit[k]) for k in ("time", "child", "parent", "carriage")),
            "different paid review capture")
    cp, parent = audit["child"], audit["parent"]
    require(cp["parent"] == parent["block"] == audit["carriage"]["parent"]
            and cp["palwCommitment"] == audit["carriage"]["root"]
            and all(digest64(key) for key in (cp["block"], cp["parent"], cp["palwCommitment"], audit["reviewStateRoot"]))
            and uint(parent["daa"]) and uint(cp["daa"]) and parent["daa"] <= cp["daa"], "invalid paid review pin")
    observed = [row["model"] for row in snapshot["models"]]
    rows = {r["model"]: r for r in audit["paidReviews"]}
    require(len(requested) == len(observed) == len(audit["paidReviews"]) == 7
            and set(observed) == set(rows) == set(requested)
            and all(uint(r["atDaa"]) and r["atDaa"] == cp["daa"] for r in rows.values()), "wrong paid review models")
    point = dict(pinnedBlock=cp["block"], selectedParent=cp["parent"], parentDaa=parent["daa"],
                 stateRoot=audit["reviewStateRoot"], committedRoot=cp["palwCommitment"])
    ordered = [rows[model] for model in requested]
    singles = [dict(point, inputs=row) for row in ordered]
    batch = dict(point, models=ordered)
    for report in reports.values():
        require(same(report, singles if isinstance(report, list) else batch), "paid CLI differs from native review")
    return dict(matched=len(peers)*len(ordered), daa=cp["daa"], batches=sum(isinstance(r, dict) for r in reports.values()))


def check_paid_materials(result):
    """Check the original seven RC3 registrations before first enrollment.

    TIR IDs commit to different fields from A16 declarations. Neither
    arithmetic equality nor market migration supplies an execution rule.
    """
    refs = json.loads(REFERENCE.with_name("verification.json").read_bytes())
    raw = REFERENCE.read_bytes()
    require(sha256(raw).hexdigest() == refs["registrySha256"], "different model registry")
    registry = {r["classId"]: r for r in json.loads(raw)["classes"]}
    legacy = {r["observed"]["class_id"]: r for r in refs["offlineA16"].values()}
    manifest = REFERENCE.parents[1] / "testnet12-candidate-2b67d21/source-declarations.sha256"
    declarations = {name.removesuffix(".declaration"): digest for digest, name in
                    (line.split() for line in manifest.read_text().splitlines())}
    base, = [k for k, v in registry.items() if v["base"]]
    require(len(registry) == 7 and len(legacy) == 3 and set(legacy) == set(declarations)
            and set(legacy) < set(registry) and base not in legacy, "different model inventory")
    tir = set(registry) - set(legacy) - {base}

    def index(rows, expected):
        require(isinstance(rows, list) and len(rows) == len(expected)
                and all(isinstance(r, dict) and digest64(r.get("model")) for r in rows)
                and {r["model"] for r in rows} == set(expected), "incomplete paid materials review")
        return {r["model"]: r for r in rows}

    materials = result.get("materials", {})
    require(isinstance(materials, dict), "incomplete paid materials review")
    reviews = index(result.get("paidReviews"), registry)
    old = index(materials.get("legacy"), legacy)
    registered = index(materials.get("tir"), tir)
    require(uint(result["peers"]) and result["peers"] == 4
            and uint(materials["wrongClassDeclarationsRejected"]) and materials["wrongClassDeclarationsRejected"] == 6,
            "incomplete declaration checks")
    # The native verifier reads the selected parent state at the child's DAA.
    # Registration must already exist at the parent. Consecutive DAAs can be equal.
    parent, at = result["parent"]["daa"], result["child"]["daa"]
    require(uint(parent) and uint(at) and parent <= at, "invalid paid materials selection")
    for model, entry in registry.items():
        review = reviews[model]
        bound = review["containerBoundDaa"]
        require(uint(review["atDaa"]) and review["atDaa"] == at
                and uint(review["registeredDaa"]) and review["registeredDaa"] == entry["registeredDaa"] <= parent
                and (bound is None or uint(bound))
                and review["artifactRoot"] == entry["artifactRoot"] and review["registeredTir"] is (model in tir),
                "different paid registration")
        if model in old:
            row, trial = old[model], legacy[model]
            require(uint(row["registeredDaa"]) and row["registeredDaa"] == entry["registeredDaa"]
                    and row["artifactRoot"] == entry["artifactRoot"]
                    and row["declarationSha256"] == declarations[model] and row["priorLogSha256"] == trial["sha256"]
                    and row["priorArithmeticStrict"] is trial["strictRegistration"]
                    and review["containerBoundDaa"] is None, "different A16 declaration or trial")
        if model in registered:
            row = registered[model]
            parts = [row[k] for k in ("graph", "layout", "inventory", "tokenizer")]
            saved = next((x for x in refs["sourceDistributions"] if x["classId"] == model), None)
            require(all(digest64(x) for x in parts[:3]) and (digest64(parts[3]) or parts[3] == "00" * 64) and row["matchesArchivedLayout"] is (saved is not None)
                    and (saved is None or (row["inventory"] == saved["inventoryRoot"]
                         and row["layout"] == saved["archivedDeclaration"]["layout_digest"])),
                    "different TIR inventory")
            encoded = (1).to_bytes(2, "little") + bytes.fromhex("".join(parts))
            require(blake2b(encoded, key=b"misaka-palw/tir/class-id/v1").hexdigest() == model,
                    "different TIR class identity")


def verify(binary, profile, out, *, negatives=False, declarations=None):
    """Validate the captured state. A negative case has to fail inside the native verifier."""
    data = out / "data.json"
    cars = sorted(out.glob("car*.bin"))
    command = [binary] if declarations is None else [binary, "--paid-materials", declarations]
    base = [*command, profile, data, *cars]
    passed = subprocess.check_output(base, timeout=90)
    result = json.loads(passed)
    require(result["peers"] == len(cars), "observer count mismatch")
    if declarations is not None:
        check_paid_materials(result)
    if not negatives:
        return result
    failures = []
    with TemporaryDirectory() as scratch:
        tmp = Path(scratch)

        def reject(name, args):
            p = subprocess.run(args, capture_output=True, timeout=90)
            require(p.returncode == 101 and b"panicked at" in p.stderr and not p.stdout, name)
            failures.append(name)

        if declarations is not None:
            manifest = REFERENCE.parents[1] / "testnet12-candidate-2b67d21/source-declarations.sha256"
            files = [line.split()[1] for line in manifest.read_text().splitlines()]
            require(len(files) == 3 and all(Path(name).name == name and name.endswith(".declaration")
                                            for name in files), "invalid declaration references")
            trial = tmp / "declarations"
            trial.mkdir()
            def bad_declarations(scope):
                reject(scope, [binary, "--paid-materials", trial, profile, data, *cars])

            for name in files[:-1]:
                (trial / name).write_bytes((Path(declarations) / name).read_bytes())
            bad_declarations("missing A16 declaration")
            (trial / files[-1]).write_bytes((trial / files[0]).read_bytes())
            bad_declarations("swapped A16 declaration")
            (trial / files[-1]).write_bytes((Path(declarations) / files[-1]).read_bytes()[:-1])
            bad_declarations("short A16 declaration")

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
            reject("three RC3 peers", [*command, profile, meta, *cars[:-1]])
        for path, value in mutations:
            changed = json.loads(data.read_bytes())
            obj = changed
            for key in path[:-1]:
                obj = obj[key]
            obj[path[-1]] = value
            meta = tmp / "changed.json"
            meta.write_text(json.dumps(changed))
            reject(".".join(map(str, path)), [*command, profile, meta, *cars])
        reject("missing carriage", base[:-1])
        wrong = tmp / "profile.json"
        wrong.write_bytes(profile.read_bytes() + b" ")
        reject("profile", [*command, wrong, data, *cars])
        damaged = tmp / "damaged.bin"
        damaged.write_bytes(cars[0].read_bytes()[:-1])
        reject("short body", [*base[:-1], damaged])
        changed = json.loads(data.read_bytes())
        body = bytearray(cars[0].read_bytes())
        body[-1] ^= 1
        damaged.write_bytes(body)
        changed["carriage"]["sha256"] = sha256(body).hexdigest()
        meta.write_text(json.dumps(changed))
        reject("damaged body with matching digest", [*command, profile, meta, *([damaged]*len(cars))])
    return dict(result=result, rejected=failures)
