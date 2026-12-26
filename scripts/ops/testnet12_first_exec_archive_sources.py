"""Bind stopped RC3 archive manifests to their pre-stop census peers, offline.

The peer observing a historical header after restart need not be the peer
that owned the stopped database. Only the native reader can match its tip.
This table does not authenticate its inputs or authorize a migration.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from testnet12_first_lead_history import RC3, audit_history, document, same
from testnet12_public_fence_preflight import digest64, require, uint, unique_object
from testnet12_stopped_db_backup import DB, UNITS


def properties(text):
    return unique_object([line.split("=", 1) for line in text.splitlines()])


def census_services(continuity, before, after, hosts):
    audit_history(before, after)
    rows = continuity["service"]
    require(len(rows) == len(after) == 4 and same(continuity["peers"], [row["who"] for row in rows]),
            "ambiguous service observation")
    # The collector fixes the host order before any service is restarted.
    # Post-restart RPC identities are not valid keys into the old census.
    require(len(hosts) == 4 and {h["unit"] for h in hosts} == set(UNITS)
            and len({h["boot"] for h in hosts}) == 4, "incomplete host observation")
    services = {}
    for row, host in zip(rows, hosts):
        unit = row["service"]
        invocation = unit["InvocationID"]
        require(re.fullmatch("[a-f0-9]{32}", invocation) and int(invocation, 16)
                and invocation not in services and unit["ActiveState"] == "active"
                and int(unit["MainPID"]) > 1 and int(unit["NRestarts"]) >= 0
                and re.fullmatch("[a-f0-9]{64}", unit["sha256"]) and int(unit["sha256"], 16),
                "invalid or repeated service invocation")
        require(host["exe"] == unit["sha256"], "different installed binary")
        services[invocation] = dict(row, unit=host["unit"], boot=host["boot"])
    require(len({r["service"]["sha256"] for r in rows}) == 1
            and same(sorted(continuity["peers"], key=lambda p: p["peer"]),
                     sorted((p for p, _ in after), key=lambda p: p["peer"])),
            "different executable, census peer or import epoch")
    return services


def bind_source(services, archive, pin_bytes, witness, through):
    before = properties(archive["before"])
    row = services.get(before["InvocationID"])
    require(row is not None and same(row["service"], dict(before, sha256=archive["exe"])),
            "different pre-stop service")
    who = row["who"]
    receipt = archive["receipt"]
    stopped = properties(archive["stopped"])
    require(receipt["unit"] == row["unit"] and receipt["bootSha256"] == row["boot"]
            and receipt["source"] == str(DB)
            and receipt["databaseOnly"] is True and receipt["deploymentAuthorized"] is False
            and stopped["MainPID"] == "0" and stopped["ActiveState"] == "inactive"
            and stopped["Result"] == "success" and receipt["stoppedSince"] == stopped["InactiveEnterTimestampMonotonic"]
            and 0 < int(stopped["ExecMainExitTimestampMonotonic"]) <= int(receipt["stoppedSince"])
            and all(uint(receipt[k]) and receipt[k] for k in ("files", "bytes"))
            and all(re.fullmatch("[a-f0-9]{64}", receipt[k]) and int(receipt[k], 16)
                    for k in ("bootSha256", "manifestSha256"))
            and receipt["manifestSha256"] == archive["manifest"], "invalid stopped archive receipt")
    pin = document(pin_bytes)
    child = witness["child"]
    observers = witness["observers"]
    require(same(pin, witness["pin"]) and len(observers) == len({p["peer"] for p in observers}) == 4
            and all(isinstance(p["peer"], str) and p["peer"] and uint(p["importEpoch"]) for p in observers)
            and all(all(p[k] == v for k, v in RC3.items()) for p in [*observers, pin, child]),
            "wrong independent pin or RC3 observers")
    require(all(digest64(pin[k]) for k in ("block", "parent", "utxoCommitment", "parentStateRoot", "vestingStateRoot"))
            and digest64(child["block"]) and len({pin["parent"], pin["block"], child["block"]}) == 3
            and all(uint(p[k]) for p in (pin, child) for k in ("daa", "blue"))
            and pin["daa"] >= through["daa"] and pin["blue"] >= through["blue"]
            and (pin["blue"] == through["blue"]) == (pin["block"] == through["block"])
            and child["parent"] == pin["block"] and same(child["parentDaa"], pin["daa"])
            and child["daa"] >= pin["daa"] and child["blue"] > pin["blue"]
            and child["palwCommitment"] == child["parentStateRoot"] == pin["vestingStateRoot"],
            "inconsistent independent child or earlier archive tip")
    return dict(peer=who["peer"], importEpoch=who["importEpoch"],
                backupManifestSha256=archive["manifest"], pinSha256=sha256(pin_bytes).hexdigest())


def source_table(services, records, through):
    require(len(records) == 4, "need four archive records")
    rows = [bind_source(services, *record, through) for record in records]
    require({a["receipt"]["unit"] for a, _, _ in records} == set(UNITS)
            and len({a["receipt"]["bootSha256"] for a, _, _ in records}) == 4
            and all(len({row[k] for row in rows}) == 4 for k in ("peer", "backupManifestSha256")),
            "repeated service, boot, peer or manifest")
    return dict(sources=sorted(rows, key=lambda r: r["peer"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("continuity", type=Path)
    parser.add_argument("hosts", type=Path, help="unit, boot and exe digests in continuity service order")
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--archive", type=Path, action="append", required=True, nargs=3,
                        metavar=("READBACK", "PIN", "OBSERVATION"))
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    before, after = (document(p.read_bytes())["observations"] for p in (args.before, args.after))
    services = census_services(document(args.continuity.read_bytes()), before, after,
                               document(args.hosts.read_bytes())["services"])
    records = [(document(r.read_bytes()), p.read_bytes(), document(w.read_bytes())) for r, p, w in args.archive]
    table = source_table(services, records, after[0][1]["point"])
    with args.out.open("x") as output:
        json.dump(table, output, sort_keys=True, allow_nan=False)


if __name__ == "__main__":
    main()
