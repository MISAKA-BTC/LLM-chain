"""Read an activated native-only checkpoint on cold copies. Never load wallet keys."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import blake2b
import json
import subprocess

from paid_archive_file import read_public
from testnet12_exec_carriers import network_domain
from protected_claim_observation import hash64, require, unsigned

# Synthetic full owner, deliberately unrelated to the treasury or recovery seats.
OWNER = "11"*64


def prepare_restore(source, home):
    from paid_devnet_archival_readback import readback
    result = readback(source)
    trial = result["isolatedNativeCrossing"]
    require(result["comparedShutdownIdentities"] is True and trial["publicMeasurement"] is False
            and unsigned(result["checkpoint"]["parentDaa"]) >= unsigned(trial["activationDaa"]),
            "expected a completed isolated crossing")
    for path, name, limit in (("paid-native-pq.json", "paid-native-pq.json", 16384),
                              ("crossing/clock", "clock", 1024)):
        with (home/name).open("xb") as stream:
            stream.write(read_public(source, path, limit))
    with (home/"source-readback.json").open("x") as stream:
        json.dump(result, stream, indent=2)
    return trial["activationDaa"], dict(KASPA_TEST_CLOCK_ISOLATED="1", MISAKA_PAID_DEVNET_CLOCK=str(home/"clock"),
                                       MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(unsigned(trial["originMs"])))


def check_wallets(manifest, record, replies):
    trial = manifest["nativePqTrial"]
    point = record["checkpoint"]
    require(len(replies) == 4 and all(r == replies[0] for r in replies)
            and trial["publicDeployment"] is False and trial["evmPq"] is False,
            "native wallet profile or responses differ")
    network = network_domain("devnet-1", point["genesis"])
    address = blake2b(network + bytes.fromhex(OWNER), key=b"MISAKA/evm/account-index/v1").digest()[:20]
    for row in replies:
        for key, expected in (("genesis", "genesis"), ("paramsId", "params"), ("scheduleId", "schedule"),
                              ("committedBy", "block"), ("selectedParent", "parent"), ("parentDaa", "parentDaa"),
                              ("root", "parentStateRoot"), ("committedRoot", "palwCommitment")):
            require(row[key] == point[expected] and type(row[key]) is type(point[expected]), "different wallet "+key)
        post = row["selectedPostState"]
        require(row["evmPq"] is False and row["enrollmentVacant"] is True
                and unsigned(row["activationDaa"]) == trial["activationDaa"] <= unsigned(row["parentDaa"])
                and post.get("network") == network.hex() and post.get("address") == address.hex()
                and post.get("balance") == "00"*32 and post["normalActive"] is True and post["account"] is None
                and hash64(post["owner"]) == OWNER and post["selected"] == point["block"]
                and unsigned(post["daa"]) == point["daa"] and unsigned(post["nonce"]) == 0
                and post["evmExists"] is False and post["depositLocked"] is False
                and post["positionOrSettlement"] is False, "unexpected owner state on empty native trial")


def inspect_wallets(cli, home, env, ports, profile, timeout, manifest, record):
    def inspect(i):
        command = [cli, "--network", "devnet-1", "--output", "json", "--rpc", f"127.0.0.1:{ports[i][2]}",
                   "--paid-devnet-profile", *profile[1:], "wallet", "native-pq", "status", "--owner", OWNER]
        return json.loads(subprocess.check_output(command, cwd=home, env=env, timeout=timeout))
    with ThreadPoolExecutor(4) as pool:
        replies = list(pool.map(inspect, range(4)))
    with (home/"restored-wallets.json").open("x") as stream:
        json.dump(replies, stream, indent=2)
    check_wallets(manifest, record, replies)


def prepare_interruption(source, home, cli_digest, node_digest):
    """Copy only bounded public observations, never permit files, signer state or executable arguments."""
    from paid_devnet_archival_readback import verify_phase
    from paid_native_pq_history import interrupted_history
    import os
    inspection = json.loads(read_public(source, "inspection.json", 1 << 20))
    require(inspection["node"] == node_digest and inspection["cli"] == cli_digest, "different interrupted binaries")
    require(not any(os.path.lexists(source/name) for name in ("STOP", "opening.json", "runtime", "funded-plan.json",
            "heartbeat.json", "reopened.json", "interrupted", "crossing/heartbeat-permit.submitted-child.tmp"))
            and not any((source/"crossing").glob("carry-*")), "unsafe resumption of an earlier attempt")
    manifest = inspection["manifest"]
    info = interrupted_history(source, manifest, verify_phase)
    prefix = home/"interrupted"
    prefix.mkdir()
    paths = ["inspection.json", "connected.json", "crossing/clock", "crossing/progress.jsonl",
             "crossing/heartbeat-permit.submitted-child"]
    paths.extend(str(p.relative_to(source)) for p in source.glob("boundary-*.json"))
    paths.extend(str(p.relative_to(source)) for p in (source/"crossing").glob("startup-*.json"))
    paths.extend(str(p.relative_to(source)) for p in source.glob("node-[1234]/*.log") if p.stem.isdecimal())
    for name in paths:
        dest = prefix/name
        dest.parent.mkdir(exist_ok=True)
        with dest.open("xb") as stream:
            stream.write(read_public(source, name, 64 << 20 if name.endswith(".log") else 16 << 20))
    require(info == interrupted_history(prefix, manifest, verify_phase), "interrupted prefix changed")
    for name in ("paid-native-pq.json", "predecessor-plan.json"):
        with (home/name).open("xb") as stream:
            stream.write(read_public(source, name, 32768))
    return info


def resume_probe(peers, manifest, address, prior):
    """Inspect an aged local tip without representing it as a synchronized checkpoint."""
    from paid_devnet_checkpoint_four import archival_observation, initial_money, check_reopen
    from paid_native_pq_crossing import progress
    from palw_devnet_spent import pinned_carriage
    from palw_fleet_pin import selected
    ids = [p.call("getInfo")["p2pId"] for p in peers]
    require(len(set(ids)) == len(ids) == 4, "missing cold peers")
    readings = []
    for i, peer in enumerate(peers):
        before = progress.sample(peer, manifest, ids, i)
        epoch, synced, at, stable = before
        require(stable and epoch == 0 and at == prior["terminal"], "unexpected cold selection")
        tip = at["sink"]
        point = selected(peer, tip)
        page = peer.call("getPalwStateCarriage", dict(blockHash=tip, offset=0, limitBytes=1024))
        require(page["available"] is True and page["header"]["hash"] == tip
                and page["parentHeader"]["hash"] == point["parent"], "inconsistent cold headers")
        point.update(parentDaa=unsigned(page["parentHeader"]["daaScore"]), parentStateRoot=page["stateRoot"],
                     genesis=manifest["genesis"], params=manifest["consensusParamsId"], schedule=manifest["consensusScheduleId"])
        carriage = pinned_carriage(peer, tip)
        money = initial_money(peer, address, manifest["premineTxid"])
        check_reopen(prior["checkpoint"], dict(checkpoint=point, money=money, carriage=carriage))
        storage = archival_observation(peer, manifest["genesis"])
        require(progress.sample(peer, manifest, ids, i) == before, "cold selection changed")
        readings.append(dict(peer=ids[i], synced=synced, importEpoch=epoch, sink=tip, virtualDaa=at["virtual"], storage=storage))
    return dict(checkpoint=point, money=money, carriage=carriage, nodes=readings, diagnosticOnly=True)
