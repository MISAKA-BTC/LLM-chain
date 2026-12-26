"""Offline consistency of the native account switch from an empty side branch."""
import argparse
import json
from pathlib import Path

from paid_archive_file import read_public
from paid_devnet_archival_readback import readback as archival
from paid_devnet_checkpoint_four import archival_stores, node_argv
from paid_native_pq_account import dev_address, keyed, one_coin, progress
from paid_native_pq_account_readback import audit, same
from paid_native_pq_account_reorg import FLOAT, check_fee, check_header, check_roots, check_switch, checked_fork, points
from paid_native_pq_history import verify_clock_logs
from paid_native_pq_ibd_readback import verify_rows
from protected_claim_observation import require, unsigned


def read(home, name):
    return progress.decode(read_public(home, name+".json", 1 << 20))


def validate_path(path, expected):
    require(len(path) == len(expected), "wrong path length")
    for row, point in zip(path, expected, strict=True):
        for key, field in [("block", "sink"), ("parent", "parent"), ("daa", "daa"), ("blue", "blue")]:
            same(row[key], point[field], "wrong selected path")


def readback(home, source, common, short, port):
    baseline = audit(source)
    first = archival(common)
    other = archival(short)
    same(first, read(source, "source-readback"), "wrong paid origin")
    old = read(source, "archival-stores")
    same(read(home, "source"), dict(selected=old, alternate=other["stores"]), "different source DBs")
    empty, initial, account = points(short), points(common), points(source)
    inspection = read(source, "inspection")
    same(read(home, "inspection"), inspection, "different profile or binaries")
    manifest = inspection["manifest"]
    for name in ("paid-genesis-short-court.borsh", "paid-native-pq.json", "base-manifest.json"):
        data = read_public(home, name, 1 << 20)
        require(data == read_public(source, name, 1 << 20), "different settings")
        if name != "base-manifest.json":
            require(data == read_public(short, name, 1 << 20), "different fork genesis or activation")
    stamp = read_public(home, "clock", 1024)
    require(stamp == read_public(source, "crossing/clock", 1024), "wrong test clock")
    clock = progress.decode(stamp)
    fork = checked_fork(empty, initial, account, other, first, clock)
    same(read(home, "fork"), fork, "different fork")
    ms = unsigned(clock["timestampMs"])
    verify_clock_logs(home, ms, ms, [])
    balance = read(source, "account/reopened-balance")
    change = balance["feeOutput"]
    actions = [read(source, f"account/{name}-accepted") for name in ("register", "rotate")]
    receipts = [r["receipt"] for r in actions]
    owner = actions[-1]["state"]
    vacant = read(source, "account/register-before-wallets")[0]["selectedPostState"]
    empty_carriage = read(short, "reopened-checkpoint")["carriage"]
    payer = read_public(home, "paid-genesis-short-court.borsh", 99814)[13236:15828]
    address = dev_address(payer)
    script = "000076c440"+keyed("kaspa-pq-v2/address/mldsa87", payer).hex()+"88a6"
    outpoints = [manifest["premineTxid"]+":41"] + [r["transactionId"]+":0" for r in receipts]
    before = read(home, "before-fork")
    require(len(before) == 4, "missing disconnected observers")
    canonical = before[0]["path"]
    validate_path(canonical, initial+account[1:])
    validate_path(before[1]["path"], empty)
    same(canonical[0], before[1]["path"][0], "common header mismatch")
    expected_dbs = [old[0], *other["stores"][1:]]
    actual = archival_stores([home/f"node-{n}" for n in range(1, 5)])
    same([r["identitySha256"] for r in actual], [r["identitySha256"] for r in expected_dbs], "wrong live DBs")
    states = None
    for phase in ("before", "synced", "disconnected", "restarted"):
        sample = read(home, ("synced" if phase in ("before", "synced") else "restarted")+"-before")
        rows = sample if phase in ("before", "disconnected") else read(home, phase)
        records = read(home, phase+"-fork")
        if phase != "before":
            report = read(home, phase+"-observations")
            verify_rows(sample, rows, report, balance, owner, receipts, script, address, phase, alternate=empty[-1]["sink"])
            if states is None:
                states = report["observations"]
            else:
                same(report["observations"], states, "different post-reorg observations")
            if phase != "disconnected":
                same(read(home, phase+"-stores"), actual, "different DB at shutdown")
        for i, (node, record) in enumerate(zip(rows, records, strict=True)):
            paid = phase != "before" or i == 0
            point = account[-1] if paid else empty[-1]
            block = point["sink"]
            header = record["header"]
            check_header(header, (balance if paid else other)["checkpoint"])
            require(node["peer"] == record["peer"] and node["sink"] == block == header["hash"]
                    and unsigned(header["blueScore"]) == point["blue"] and unsigned(header["daaScore"]) == point["daa"]
                    and header["acceptedIdMerkleRoot"] == record["path"][-1]["root"]
                    and record["virtualParents"] == [block] and record["selected"] is True, "wrong fork selection")
            same(record["path"], canonical if paid else before[1]["path"], "different selected path")
            same(header, before[0 if paid else 1]["header"], "changed tip header")
            same(record["carriage"], balance["carriage"] if paid else empty_carriage, "different parent state")
            same(record["emptyTreasury"], None if paid else first["money"], "changed empty branch bonds")
            same(record["owner"], owner["selectedPostState"] if paid else dict(vacant, selected=block, daa=point["daa"]),
                 "different owner transition")
            check_fee(record["fee"], point, outpoints, paid, script, balance)
            coin = one_coin(record["index"], change["transactionId"] if paid else manifest["premineTxid"],
                            0 if paid else 41, balance["remaining"] if paid else FLOAT, script)
            require(record["index"][0]["address"] == address
                    and coin["blockDaaScore"] == (balance["feeDaa"] if paid else 0), "different change index")
            if i and phase != "before":
                require(record["oldSelected"] is False, "old tip remained selected")
                check_header(record["previousHeader"], other["checkpoint"])
                same(record["previousHeader"], before[i]["header"], "wrong disconnected tip")
                check_switch(record["changes"], fork, receipts)
                check_roots(record["changes"], canonical, receipts)
    for i in range(4):
        store = home/f"node-{i+1}"
        for log in store.glob("[0-9]*.log"):
            argv = read(store, log.stem)
            profile = ["devnet-1", str(home/"paid-genesis-short-court.borsh"), manifest["manifestSha256"],
                       argv[5], "--paid-native-pq", str(home/"paid-native-pq.json"), manifest["nativePqTrial"]["inputSha256"]]
            same(argv, node_argv(argv[0], profile, store, [port+10*i+j for j in range(5)], i, True), "wrong launch")
    return dict(scope="archived fork observations", removed=4, added=10, switched=3,
                generation=baseline["generation"], oldFeeSpent=True, paidUndo=False, publicMeasurement=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--base", type=Path, required=True)
    parser.add_argument("--empty", type=Path, required=True)
    parser.add_argument("--port-base", type=int, required=True)
    args = parser.parse_args()
    paths = [p.resolve(strict=True) for p in (args.directory, args.source, args.base, args.empty)]
    print(json.dumps(readback(*paths, args.port_base), indent=2))
