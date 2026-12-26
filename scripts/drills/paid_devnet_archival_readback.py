"""Read a stopped --all-archival checkpoint. No peer calls, keys or DB mutations.

This checks consistency of saved observations and local RocksDB identities.
It does not independently execute the ledger or issue a GC2 bootstrap approval.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

import paid_native_pq_trial as native_pq
from paid_archive_file import read_public
from paid_devnet_checkpoint_four import archival_stores, check_reopen, digest, require_archival
from protected_claim_observation import hash64, require, unsigned

PHASES = ("heartbeat", "stopped-mining", "reopened")


def sha(value):
    require(isinstance(value, str) and re.fullmatch("[a-f0-9]{64}", value), "invalid 32-byte identifier")
    return value


def verify_phase(manifest, rows, record):
    require(manifest["network"] == "devnet-1", "unexpected network")
    genesis = hash64(manifest["genesis"])
    identity = dict(genesis=genesis, params=sha(manifest["consensusParamsId"]),
                    schedule=sha(manifest["consensusScheduleId"]))
    ids = [r["peer"] for r in rows]
    require(len(ids) == len(set(ids)) == 4 and all(type(i) is str and i for i in ids), "duplicate or missing peer")
    require(len(rows[0]["links"]) == 3 and set(rows[0]["links"]) == set(ids[1:])
            and all(r["links"] == [ids[0]] for r in rows[1:]), "inconsistent peer topology")
    sink = hash64(rows[0]["sink"])
    require(sink != genesis and all(r["synced"] is True and r["sink"] == sink for r in rows),
            "unconverged checkpoint")
    for row in rows:
        require_archival(row["storage"], genesis)
    if record is None:
        return
    nodes, point, money, image = (record[k] for k in ("nodes", "checkpoint", "money", "carriage"))
    require(len(nodes) == 4 and point["block"] == sink and point["utxoCommitment"] == hash64(manifest["utxoCommitment"]),
            "checkpoint block or treasury commitment changed")
    require(hash64(point["parentStateRoot"]) == image["root"] and hash64(point["parent"]) == image["parent"]
            and unsigned(image["bytes"]) > 0, "checkpoint parent state mismatch")
    sha(image["sha256"])
    require(unsigned(money["count"]) == 9 and unsigned(money["sompi"]) > 0, "unexpected treasury totals")
    sha(money["entriesSha256"])
    require(all(point[k] == value for k, value in identity.items()), "wrong checkpoint profile")
    for i, (node, row) in enumerate(zip(nodes, rows), 1):
        require(unsigned(node["node"]) == i and all(node[k] == value for k, value in identity.items())
                and all(node[k] == row[k] for k in ("peer", "storage", "sink"))
                and unsigned(node["selectedDaa"]) == unsigned(point["daa"]), "node does not match phase")
        require_archival(node["storage"], genesis)


def verify(manifest, phases, snapshots, stores):
    require(len(stores) == len({r["consensusDb"] for r in stores}) ==
            len({sha(r["identitySha256"]) for r in stores}) == 4, "not four distinct databases")
    for name in PHASES:
        verify_phase(manifest, phases[name], None if name == "heartbeat" else snapshots[name])
    check_reopen(snapshots["stopped-mining"], snapshots["reopened"])


def verify_native_profile(home, manifest, read):
    data = read_public(home, "paid-native-pq.json", 16384)
    settings = json.loads(data)
    activation = unsigned(settings["activation_daa"])
    base = read("base-manifest")
    expected = native_pq.settings_for(base, activation, settings["recovery_roster"])
    require(settings == expected and unsigned(settings["version"]) == unsigned(settings["recovery_generation"]) == 1,
            "wrong native trial settings")
    native_pq.verify_summary(base, manifest, activation, hashlib.sha256(data).hexdigest())
    return activation


def readback(home, *, extended_from=None):
    def read(name):
        return json.loads(read_public(home, name + ".json", 1 << 20))

    inspection = read("inspection")
    manifest = inspection["manifest"]
    genesis = read_public(home, "paid-genesis-short-court.borsh", 1 << 20)
    require(hashlib.sha256(genesis).hexdigest() == manifest["manifestSha256"], "wrong genesis pin")
    phases = {name: read(name) for name in PHASES}
    snapshots = {name: read(name + "-checkpoint") for name in PHASES[1:]}
    stores = archival_stores([home / f"node-{i}" for i in range(1, 5)])
    verify(manifest, phases, snapshots, stores)
    # First runs may predate recording IDENTITY at shutdown. Never backfill a historical observation.
    pinned = (home / "archival-stores.json").exists()
    if pinned:
        expected = [dict(db, **{k: node[k] for k in ("node", "peer", "storage")})
                    for db, node in zip(stores, snapshots["reopened"]["nodes"])]
        require(read("archival-stores") == expected, "database identity differs from shutdown observation")
    extra = {}
    if "nativePqTrial" in manifest or (home / "paid-native-pq.json").exists():
        require(pinned, "missing native trial shutdown identities")
        activation = verify_native_profile(home, manifest, read)
        if extended_from is not None:
            from paid_native_pq_history import extension_anchor, segment
            saved = readback(extended_from)
            require(saved == read("source-readback") and not (home/"interrupted").exists()
                    and read_public(home, "clock", 1024) == read_public(extended_from, "crossing/clock", 1024)
                    and read_public(home, "paid-native-pq.json", 16384) == read_public(extended_from, "paid-native-pq.json", 16384)
                    and [r["identitySha256"] for r in stores] == [r["identitySha256"] for r in saved["stores"]],
                    "wrong extension source")
            prior = extension_anchor(extended_from, saved)
            extra["isolatedEmptyExtension"] = segment(home, manifest, phases, snapshots, read, verify_phase, prior=prior)
        elif (home/"crossing").exists():
            from paid_native_pq_history import verify_history
            extra["isolatedNativeCrossing"] = verify_history(home, manifest, phases, snapshots, read, verify_phase)
        else:
            for record in snapshots.values():
                native_pq.verify_pre_activation(record, activation)
            extra["nativePqPreActivation"] = manifest["nativePqTrial"]
    require(extended_from is None or "isolatedEmptyExtension" in extra, "missing empty extension")
    return dict(scope="archival checkpoint consistency only", commitment=manifest["utxoCommitment"],
                build=manifest["build"]["sourceCommit"], checkpoint=snapshots["reopened"]["checkpoint"],
                money=snapshots["reopened"]["money"], stores=stores, comparedShutdownIdentities=pinned,
                gc2BootstrapVerified=False, **extra)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--extended-from", type=Path)
    args = parser.parse_args()
    print(json.dumps(readback(args.directory, extended_from=args.extended_from), indent=2))
