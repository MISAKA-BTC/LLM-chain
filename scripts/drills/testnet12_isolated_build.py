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
