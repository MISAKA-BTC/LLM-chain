"""Check the two pinned Mac build receipts for a single isolated run."""
import json
import mmap
import os


def check_recipe(recipe, commit, tree, expected, floor):
    cmd = recipe["cmd"]
    flags = recipe["flags"]
    if (recipe["pin"] != commit or recipe["tree"] != tree or recipe["free"] < floor
            or flags["RUSTY_KASPA_EXPECTED_COMMIT"] != commit or flags["CARGO_INCREMENTAL"] != "0"
            or flags["CARGO_PROFILE_DEV_DEBUG"] != "0" or "RUSTY_KASPA_NO_COMMIT_HASH" in flags):
        raise ValueError("unexpected isolated build inputs")
    args = cmd[cmd.index("build") + 1:]
    if (not {"--locked", "--offline", "--timings"} <= set(args) or args.count("--features") != 1
            or set(args[args.index("--features")+1].split(",")) !=
            {"misaka-cli/paid-devnet", "kaspad/private-integration-clock", "kaspad/evm"}):
        raise ValueError("incomplete isolated build flags")
    targets = [(key, args[i+1]) for i, key in enumerate(args) if key in ("--bin", "--example")]
    if sorted(targets) != sorted(expected):
        raise ValueError("unexpected isolated targets")


def isolated_build(policy, inputs, expected_hash):
    """Never substitute the isolated tools for ordinary public builds."""
    policy.need(policy.digest(inputs) == expected_hash, "isolated input manifest changed")
    data = policy.read(inputs)
    output = policy.BUILD / policy.COMMIT[:9]
    roles = {"node": "misaka-rfc12-private-node", "cli": "misaka",
             "provider": "palw-evidence", "metadataHelper": "verify-paid-devnet"}
    inventory = policy.read(output / "isolated-hashes.json")
    policy.need(data["commit"] == policy.COMMIT and inventory == data["tools"]
                and set(inventory) == set(roles.values()), "artifact inventory changed")
    tree = policy.read(policy.VERIFICATION / "pin.json")["tree"]
    plans = {"cli": [("--bin", "misaka")],
             "private": [("--bin", roles["node"]), ("--bin", roles["provider"]), ("--example", roles["metadataHelper"])]}
    for stage, targets in plans.items():
        paths = {k: policy.check_record(item, policy.BUILD) for k, item in data["builds"][stage].items()}
        recipe = policy.read(paths["recipe"])
        check_recipe(recipe, policy.COMMIT, tree, targets, policy.FREE_FLOOR)
        probe = "cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH=" + policy.COMMIT
        policy.need(probe in paths["probe"].read_text().splitlines(), "wrong embedded-commit probe")
        rows = [json.loads(line) for line in paths["stats"].read_text().splitlines()]
        policy.need(rows and all(row[1] >= policy.FREE_FLOOR for row in rows)
                    and all(a[0] < b[0] for a, b in zip(rows, rows[1:])), "invalid build resource history")
        log = paths["log"].read_text().splitlines()
        policy.need(log and log[-1].strip().startswith("Finished `dev` profile ")
                    and not any(line.startswith("error:") for line in log), "build did not finish")
    tools = {}
    for role, executable in roles.items():
        path = output / executable
        record = policy.record(path)
        policy.need(record["sha256"] == inventory[executable] and os.access(path, os.X_OK),
                    "isolated tool changed: " + executable)
        if role != "metadataHelper":
            with path.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as contents:
                policy.need(contents.find(policy.COMMIT.encode()) >= 0, "missing embedded commit")
        tools[role] = record
    return dict(status="PASS", sourceCommit=policy.COMMIT, scope="ISOLATED_ONLY", tools=tools,
                builds=data["builds"], inputManifest=policy.record(inputs), publicQualification=False)


def check_combined_history(rows, floor):
    if (not rows or any(type(r["free"]) is not int or r["free"] < floor
                        or type(r["at"]) is not int or r["at"] <= 0 for r in rows)
            or any(a["at"] >= b["at"] for a, b in zip(rows, rows[1:]))):
        raise ValueError("invalid combined build resource history")
    return min(r["free"] for r in rows)


def reviewed_combined_build(policy, review_hash, history_hashes):
    """Check a separately reviewed, isolated four-target build with a helper-only pin exception."""
    base = policy.BUILD
    review = base / "review226.json"
    need = policy.need
    need(policy.digest(review) == review_hash, "build review changed")
    data = policy.read(review)
    commit = policy.COMMIT
    tree = policy.read(policy.VERIFICATION / "pin.json")["tree"]
    need(data["gate"] == 226 and data["scope"] == "ISOLATED_ONLY"
         and data["publicQualification"] is False and data["originalsUnchanged"] is True
         and data["source"] == data["probeFullCommit"] == commit and data["tree"] == tree
         and data["buildExit"] == data["checkExit"] == 0 and data["supervisorExit"] == 1
         and policy.secure_file(base / "gate.exit").read_text().strip() == "1", "unexpected review")
    need(set(data["sha256"]) == {"actual.log", "binaries.json", "build.log", "check.log",
                                 "gate.log", "gate.py", "inputs.json"}, "incomplete build review")
    for name, digest in data["sha256"].items():
        need(policy.digest(base / name) == digest, "reviewed input changed: " + name)
    probe = "cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH=" + commit
    need(probe in (base / "actual.log").read_text().splitlines(), "build probe mismatch")
    log = (base / "gate.log").read_text().splitlines()
    need(log[-1] == "AssertionError" and "assert all(r['embeddedCommit'] for r in out.values())"
         in [line.strip() for line in log[-5:]], "unexpected supervisor failure")
    recipe = policy.read(base / "inputs.json")
    cmd = recipe["build"]
    idx = cmd.index("build")
    need(recipe["pin"] == commit and recipe["tree"] == tree and recipe["free"] >= policy.FREE_FLOOR
         and cmd[1:] == data["build"] and recipe["check"] == cmd[:idx] + ["check"] + cmd[idx+1:],
         "unexpected combined build recipe")
    # The reviewed gate.py digest binds the environment assertions and the exact invocation.
    roles = {"node": "misaka-rfc12-private-node", "cli": "misaka",
             "provider": "palw-evidence", "metadataHelper": "examples/verify-paid-devnet"}
    args = cmd[idx+1:]
    targets = [(key, args[i+1]) for i, key in enumerate(args) if key in ("--bin", "--example")]
    need(sorted(targets) == sorted(("--example" if "/" in v else "--bin", v.split("/")[-1])
                                  for v in roles.values())
         and {"--locked", "--offline", "--timings"} <= set(args) and args.count("--features") == 1
         and set(args[args.index("--features")+1].split(",")) ==
         {"misaka-cli/paid-devnet", "kaspad/private-integration-clock", "kaspad/evm"}, "wrong targets")
    reports = {}
    history = []
    for stage in ("check", "build"):
        stats = base / (stage + ".ndjson")
        need(policy.digest(stats) == history_hashes[stage], "resource log changed")
        rows = [json.loads(row) for row in stats.read_text().splitlines()]
        need(len(rows) > 1, "missing samples")
        history.extend(rows)
        path = base / (stage + ".log")
        lines = path.read_text().splitlines()
        need(any(line.endswith(f" {stage} 0 " + data["sha256"][path.name]) for line in log)
             and any(line.strip().startswith("Finished `dev` profile ") for line in lines)
             and not any(line.startswith(("error:", "error[")) for line in lines), "incomplete " + stage)
        reports[stage] = {k: policy.record(p) for k, p in dict(stats=stats, log=path,
                          recipe=base / "inputs.json", probe=base / "actual.log").items()}
    need(check_combined_history(history, policy.FREE_FLOOR) == data["minimumFreeBytes"],
         "resource minimum changed")
    inventory = policy.read(base / "binaries.json")
    need(inventory == data["binaries"] and set(inventory) == set(roles.values()), "inventory mismatch")
    tools = {}
    for role, name in roles.items():
        path = base / "out/debug" / name
        record = policy.record(path)
        item = inventory[name]
        need(record["sha256"] == item["sha256"] and path.stat().st_size == item["bytes"]
             and os.access(path, os.X_OK), "isolated executable changed: " + name)
        with path.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as contents:
            embedded = contents.find(commit.encode()) >= 0
        need(embedded == item["embeddedCommit"] == (role != "metadataHelper"), "wrong embedded pin")
        tools[role] = record
    return dict(status="PASS", sourceCommit=commit, scope="ISOLATED_ONLY", tools=tools,
                builds=reports, inputManifest=policy.record(review), publicQualification=False,
                supervisorExit=1, separateReview=data["separateReview"])
