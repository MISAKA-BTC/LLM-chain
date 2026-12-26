"""Verify two stopped shallow account sync cycles against their archived source. No network or signing."""
import argparse
import json
from pathlib import Path

from paid_archive_file import read_public
from paid_devnet_checkpoint_four import archival_stores, node_argv
from paid_native_pq_account import dev_address, keyed, progress
from paid_native_pq_account_ibd import check_storage, check_stores, require_disconnected, ibd_log
from paid_native_pq_account_readback import audit, same
from paid_native_pq_history import check_fence, verify_clock_logs
from protected_claim_observation import require, unsigned


def verify_rows(before, rows, report, expected, state, receipts, script, address, phase, *, alternate=None):
    at = expected["checkpoint"]
    block = at["block"]
    require_disconnected(before, at["genesis"] if alternate is None else alternate, block, phase != "synced")
    ids = [r["peer"] for r in before]
    require([r["peer"] for r in rows] == ids and [n["peer"] for n in report["nodes"]] == ids
            and len(report["observations"]) == 4, "missing or changed peers")
    same(report["checkpoint"], at, "changed checkpoint")
    same(report["wallets"], [state]*4, "different selected policy")
    virtual = expected["virtualDaa"]
    for i, (row, node, observed) in enumerate(zip(rows, report["nodes"], report["observations"], strict=True)):
        links = [] if phase == "disconnected" else (ids[1:] if not i else ids[:1])
        require(row["synced"] is True and row["sink"] == block
                and sorted(row["links"]) == sorted(links), "unconverged topology")
        require(node["sink"] == block and unsigned(node["virtualDaa"]) == virtual
                and unsigned(node["selectedDaa"]) == at["daa"] and unsigned(node["importEpoch"]) == 0
                and all(node[k] == at[k] for k in ("genesis", "params", "schedule")), "wrong imported profile")
        check_storage(observed["storage"], i, at["genesis"], virtual, all_archival=alternate is not None)
        check_fence(observed["fence"], virtual, expected["nativeActivation"])
        same(observed["receipts"], receipts, "missing selected signed carrier")
        same(observed["carriage"], expected["carriage"], "different parent state")
        same(observed["treasury"], expected["treasury"], "different bonds, treasury or fee income")
        same(observed["change"]["outpoint"], expected["feeOutput"], "wrong change outpoint")
        require(observed["change"]["address"] == address, "wrong change address")
        change = observed["change"]["utxoEntry"]
        require(change["scriptPublicKey"] == script and change["isCoinbase"] is False
                and unsigned(change["amount"]) == expected["remaining"]
                and unsigned(change["blockDaaScore"]) == expected["feeDaa"], "different fee change")
        page = observed["ownerPage"]
        require(page["entries"] == [] and page["nextCursor"] == "", "incomplete native owner scan")


def readback(home, source, base):
    def read(root, name):
        return progress.decode(read_public(root, name+".json", 1 << 20))

    record = audit(source)
    inspection = read(source, "inspection")
    same(read(home, "inspection"), inspection, "different node or CLI profile")
    old = read(source, "archival-stores")
    expected = read(source, "account/reopened-balance")
    at = expected["checkpoint"]
    same(read(home, "source"), dict(baseline=record, identities=old, sink=at["block"], fresh=[2, 3, 4]),
         "different cold source")
    for name in ("paid-genesis-short-court.borsh", "paid-native-pq.json", "base-manifest.json"):
        require(read_public(source, name, 1 << 20) == read_public(home, name, 1 << 20), "changed genesis or settings")
    clock = read_public(home, "clock", 1024)
    require(clock == read_public(source, "crossing/clock", 1024), "wrong clock")
    stamp = unsigned(progress.decode(clock)["timestampMs"])
    verify_clock_logs(home, stamp, stamp, [])
    payer = read_public(home, "paid-genesis-short-court.borsh", 99814)[13236:15828]
    script = "000076c440"+keyed("kaspa-pq-v2/address/mldsa87", payer).hex()+"88a6"
    actions = [read(source, f"account/{op}-accepted") for op in ("register", "rotate")]
    receipts = [action["receipt"] for action in actions]
    previous = None
    baseline = None
    for phase in ("synced", "disconnected", "restarted"):
        before = read(home, ("synced" if phase == "synced" else "restarted")+"-before")
        report = read(home, phase+"-observations")
        rows = before if phase == "disconnected" else read(home, phase)
        verify_rows(before, rows, report, expected, actions[-1]["state"], receipts, script, dev_address(payer), phase)
        if baseline is None:
            baseline = report["observations"]
        else:
            same(report["observations"], baseline, "post-sync observations changed")
        if phase == "disconnected":
            continue
        current = read(home, phase+"-stores")
        check_stores(current, old, previous)
        previous = current
    stores = [home/f"node-{n}" for n in range(1, 5)]
    same(archival_stores(stores), previous, "changed database since shutdown")
    manifest = inspection["manifest"]
    counts = []
    for i, store in enumerate(stores):
        logs = sorted(p for p in store.glob("*.log") if p.stem.isdecimal())
        require(len(logs) == 2, "missing session")
        for n, log in enumerate(logs):
            args = read(store, log.stem)
            profile = ["devnet-1", str(home/"paid-genesis-short-court.borsh"), manifest["manifestSha256"],
                       args[5], "--paid-native-pq", str(home/"paid-native-pq.json"), manifest["nativePqTrial"]["inputSha256"]]
            ports = [base+10*i+j for j in range(5)]
            same(args, node_argv(args[0], profile, store, ports, i, False), "wrong launcher configuration")
            raw = read_public(store, log.name, 64 << 20)
            if i and not n:
                counts.append(ibd_log(raw, f"127.0.0.1:{base}", at))
            else:
                require(b"IBD started with peer" not in raw, "unexpected hub or restart IBD")
    return dict(disconnectedStateVerified=True, scope="shallow IBD and startup observations only", processedBodies=counts,
                selectedDaa=at["daa"], virtualDaa=expected["virtualDaa"], generation=record["generation"],
                freshArchival=1, freshPruned=2, pruningPointImport=False, publicMeasurement=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--port-base", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps(readback(args.directory.resolve(strict=True), args.source.resolve(strict=True), args.port_base), indent=2))
