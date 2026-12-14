"""Prepare public T12 recovery and migration evidence. Never signs or activates."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import re
import sys

import testnet12_public_fence_preflight as gate
import testnet12_pq_migration_inputs as migration
import testnet12_pq_recovery_inputs as recovery

NETWORK = "testnet-12"


def capture(peers, out):
    """Read the selected tip's accounts and the *parent* state it authenticates."""
    from paid_devnet_resume import read_committed_court_rows
    from palw_devnet_spent import pinned_carriage
    from palw_fleet_pin import observe
    from testnet12_offline_db_migration import economic_snapshot, obligation_snapshot

    gate.require(len(peers) == 4, "four peers required")
    block = peers[0].call("getBlockDagInfo")["sink"]
    with ThreadPoolExecutor(4) as pool:
        before = observe(peers, block, map_peers=pool.map)
        gate.snapshot(before)
        cp = before["checkpoint"]

        def read(item):
            i, rpc = item
            carriage = pinned_carriage(rpc, block, out if i == 0 else None)
            gate.require(carriage["root"] == cp["parentStateRoot"] and carriage["parent"] == cp["parent"],
                         "carriage differs from selected parent")
            return dict(parentCarriage=carriage, parentObligations=obligation_snapshot(read_committed_court_rows(rpc, cp)),
                        tipAccounting=economic_snapshot(rpc, cp))

        rows = list(pool.map(read, enumerate(peers)))
        after = observe(peers, block, map_peers=pool.map)
    gate.require(len({json.dumps(row, sort_keys=True, allow_nan=False) for row in rows}) == 1,
                 "accounting or parent inventory differs")
    record = dict(before=before, after=after, diagnosticOnly=True, **rows[0])
    stable(record)
    return record


def stable(record):
    start, peers, daa = gate.snapshot(record["before"])
    end, final_peers, final_daa = gate.snapshot(record["after"])
    cp = record["before"]["checkpoint"]
    gate.require(set(cp) == set(gate.IDENTITY) | {"block", "parent", "blue", "daa", "palwCommitment",
                 "utxoCommitment", "parentStateRoot"}, "unexpected checkpoint fields")
    gate.require(record["diagnosticOnly"] is True and start <= end and peers == final_peers
                 and daa == final_daa and cp == record["after"]["checkpoint"], "tip or import changed")
    parent = record["parentCarriage"]
    gate.require(set(parent) == {"parent", "root", "bytes", "sha256"}, "unexpected parent fields")
    gate.require(parent["root"] == cp["parentStateRoot"] and parent["parent"] == cp["parent"]
                 and gate.uint(parent["bytes"]) and 0 < parent["bytes"] <= 64 << 20, "wrong carriage")
    return cp


def capture_local(ports, dest):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "drills"))
    from misaka_wrpc_json import WsRpc

    gate.require(len(set(ports)) == 4 and all(0 < p < 65536 for p in ports), "invalid local ports")
    dest.mkdir(mode=0o700)
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in ports]
        with (dest / "parent.borsh").open("xb") as out:
            record = capture(clients, out)
    # A partial export has no completed capture and cannot be used as a template.
    with (dest / "capture.json").open("x") as f:
        json.dump(record, f, indent=2, sort_keys=True, allow_nan=False)
        f.write("\n")


def encoded(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def load(path):
    with path.open("rb") as stream:
        raw = stream.read((64 << 20) + 1)
    gate.require(len(raw) <= 64 << 20, "record too large")
    return json.loads(raw, object_pairs_hook=gate.unique_object), hashlib.sha256(raw).hexdigest()


def source(directory):
    record, digest = load(directory / "capture.json")
    cp = stable(record)
    parent = record["parentCarriage"]
    with (directory / "parent.borsh").open("rb") as stream:
        data = stream.read(parent["bytes"] + 1)
    gate.require(len(data) == parent["bytes"] and hashlib.sha256(data).hexdigest() == parent["sha256"],
                 "parent export mismatch")
    native = record["tipAccounting"]
    amounts = native["amounts"]
    for key in ("movedSompi", "burnedSompi", "liveSompi", "createdSompi"):
        migration._quantity(amounts[key], "invalid native amount")
    gate.require(gate.digest64(native["vestingStateRoot"]) and gate.uint(native["counts"]["liveRows"])
                 and gate.uint(native["counts"]["tipDaa"]), "invalid vesting snapshot")
    migration._hash(record["parentObligations"]["courtRowsSha256"], 64, "invalid parent obligations")
    gate.require(native["counts"]["tipDaa"] == cp["daa"] and
                 int(amounts["createdSompi"]) == sum(int(amounts[k]) for k in ("movedSompi", "burnedSompi", "liveSompi")),
                 "native accounting mismatch")
    return dict(network=NETWORK, captureSha256=digest, checkpoint=cp, parentCarriage=parent,
                parentCourtSha256=record["parentObligations"]["courtRowsSha256"],
                vestingRoot=native["vestingStateRoot"], liveSompi=amounts["liveSompi"], liveRows=native["counts"]["liveRows"])


def blank(origin):
    data = recovery.template()
    genesis = origin["checkpoint"]["genesis"]
    data.update(network=recovery.network_id(bytes.fromhex(genesis)).hex(), genesis=genesis)
    return dict(format="t12-offline-inventory-1", source=origin, recovery=data, assets=migration.template(),
                ownerRecords=[], enrollmentEvidence=None, inventoryEvidence=None)


def check_source(origin, packet):
    skeleton = blank(origin)
    gate.require(type(packet) is dict and packet.keys() == skeleton.keys()
                 and packet["format"] == skeleton["format"] and encoded(packet["source"]) == encoded(origin),
                 "wrong source or preparation format")
    return skeleton


def review(origin, packet):
    """Cross-check projections. Signed bytes and ledger membership require independent verification."""
    check_source(origin, packet)
    roster = recovery.check(packet["recovery"])
    assets = migration.check(packet["assets"])
    for field in ("enrollmentEvidence", "inventoryEvidence"):
        migration._hash(packet[field], 64, "missing independent evidence")
    gate.require(packet["enrollmentEvidence"] != packet["inventoryEvidence"], "distinct evidence required")
    rights = packet["assets"]["inventory"]["rights"]
    reward_rows = [r for r in rights if r["kind"] == "reward"]
    gate.require(len(reward_rows) == origin["liveRows"] and
                 sum(int(r["quantity"]) for r in reward_rows) == int(origin["liveSompi"]), "live native rewards differ")
    dest = packet["assets"]["migration"]
    by_owner = {r["owner"]: r for r in dest["registrations"]}
    expected = {r["id"]: r["owner"] for r in dest["rights"] if r["disposition"] == "migrate"}
    seen = set()
    authorized_owners = set()
    gate.require(type(packet["ownerRecords"]) is list, "invalid owner records")
    for row in packet["ownerRecords"]:
        gate.require(type(row) is dict and set(row) == {"owner", "rights", "statement", "verificationReceipt",
                     "network", "genesis", "checkpoint", "nonce", "deadlineDaa", "recipient", "pqKey"},
                     "wrong owner evidence fields")
        migration._hash(row["owner"], 128, "invalid owner")
        match = by_owner.get(row["owner"])
        gate.require(match and all(row[k] == match[k] for k in ("recipient", "pqKey", "statement", "verificationReceipt"))
                     and row["checkpoint"] == origin["checkpoint"]["block"]
                     and all(row[k] == packet["recovery"][k] for k in ("network", "genesis")),
                     "wrong owner registration or chain")
        gate.require(row["owner"] not in authorized_owners, "reused owner statement")
        gate.require(gate.uint(row["nonce"]) and gate.uint(row["deadlineDaa"])
                     and origin["checkpoint"]["daa"] < row["deadlineDaa"] < 2**64 - 1,
                     "invalid nonce or expired migration evidence")
        authorized_owners.add(row["owner"])
        gate.require(type(row["rights"]) is list and row["rights"], "missing approved rights")
        for right in row["rights"]:
            migration._hash(right, 128, "invalid right")
            gate.require(right not in seen and expected.get(right) == row["owner"], "wrong or reused authority")
            seen.add(right)
    gate.require(seen == expected.keys(), "incomplete authorization coverage")
    return dict(scope="offline_consistency_only", captureSha256=origin["captureSha256"], recovery=roster, assets=assets)


def gaps(origin, packet):
    """List missing public fields without echoing supplied values or inferring a zero balance."""
    skeleton = check_source(origin, packet)
    missing = []

    def visit(form, submitted, prefix):
        if isinstance(form, dict):
            gate.require(type(submitted) is dict and submitted.keys() == form.keys(), "unexpected submission shape")
            for key, child in form.items():
                visit(child, submitted[key], f"{prefix}.{key}" if prefix else key)
        elif isinstance(form, list):
            gate.require(type(submitted) is list, "invalid collection")
            if form:  # Ordered seats. Empty rights/obligation lists require independent coverage.
                gate.require(4 <= len(submitted) <= 64 and len(submitted) % 3 == 1, "invalid seat count")
                for i, row in enumerate(submitted):
                    visit(form[0], row, f"{prefix}[{i}]")
        elif submitted is None:
            missing.append(prefix)

    visit(skeleton, packet, "")
    inventory = packet["assets"]["inventory"]
    rewards = [r for r in inventory["rights"] if r.get("kind") == "reward"]
    return dict(scope="missing_fields_only", missingFields=missing,
                expectedNativeRewards=origin["liveRows"], suppliedNativeRewards=len(rewards),
                submittedOwnerStatements=len(packet["ownerRecords"]), captureSha256=origin["captureSha256"])


def market_summary(origin, report):
    """Check the output of palw-market-migration-audit, not the tip's EVM order history."""
    cp = origin["checkpoint"]
    gate.require(type(report["version"]) is int and report["version"] == 1 and
                 report["selectedBlock"] == cp["parent"] and report["palwRoot"] == cp["parentStateRoot"]
                 and gate.uint(report["daa"]) and report["daa"] <= cp["daa"], "market parent mismatch")
    for field in ("models", "legacyHoldings", "retainedClaims", "queuedNativePayouts"):
        gate.require(type(report[field]) is list, "invalid market export")
    models = {}
    for row in report["models"]:
        line = row["line"]
        gate.require(gate.digest64(line) and line not in models, "invalid or duplicate model")
        models[line] = row["convertedAmounts"]
    holders = {}
    seen = set()
    for row in report["legacyHoldings"]:
        line = row["line"]
        migration._hash(row["legacyOwner"], 128, "invalid legacy owner")
        pair = (line, row["legacyOwner"])
        gate.require(models.get(line) is not None and pair not in seen, "unknown or duplicate holding")
        seen.add(pair)
        for key in ("whole", "atoms"):
            migration._quantity(row[key], "invalid POSITION amount")
        gate.require(int(row["atoms"]) == int(row["whole"]) * 100_000_000, "POSITION scale mismatch")
        holders[line] = holders.get(line, 0) + int(row["atoms"])
    for line, amounts in models.items():
        if amounts is not None:
            for field in ("holderAtoms", "inventoryAtoms", "issuedAtoms", "retiredAtoms",
                          "realSompi", "lockedSeedSompi", "virtualSompi"):
                migration._quantity(amounts[field], "invalid market quantity")
                gate.require(int(amounts[field]) < 2**128, "market quantity overflow")
            gate.require(int(amounts["inventoryAtoms"]) > 0 and int(amounts["issuedAtoms"]) ==
                         sum(int(amounts[k]) for k in ("holderAtoms", "inventoryAtoms", "retiredAtoms")),
                         "POSITION supply mismatch")
            gate.require(int(amounts["realSompi"]) >= int(amounts["lockedSeedSompi"]) and
                         0 < int(amounts["realSompi"]) + int(amounts["virtualSompi"]) < 2**128,
                         "market reserve mismatch")
            gate.require(int(amounts["holderAtoms"]) == holders.get(line, 0), "POSITION totals differ")
    for payout in report["queuedNativePayouts"]:
        migration._quantity(payout["sompi"], "invalid legacy payout")
    return dict(scope="parent_palw_inventory_only", marketSettlementVerified=False, parentDaa=report["daa"],
                modelLines=len(models), legacyHoldings=len(seen), distinctLegacyOwners=len({o for _, o in seen}),
                retainedClaims=len(report["retainedClaims"]),
                queuedNativePayouts=len(report["queuedNativePayouts"]),
                queuedSompi=str(sum(int(row["sompi"]) for row in report["queuedNativePayouts"])),
                captureSha256=origin["captureSha256"])


def safe_reason(error):
    # Parser exceptions may contain portions of a submitted file.
    if type(error) is ValueError and re.fullmatch(r"[a-zA-Z0-9 _.:,-]{1,140}", str(error)):
        return str(error)
    return "invalid or unavailable evidence"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--capture", nargs=4, type=int, metavar="PORT")
    mode.add_argument("--template", action="store_true")
    mode.add_argument("--commitments", type=Path)
    mode.add_argument("--check", type=Path)
    mode.add_argument("--gaps", type=Path)
    mode.add_argument("--market", type=Path)
    args = parser.parse_args()
    result = dict(activationAllowed=False, signaturesVerified=False, ledgerWrites=False)
    try:
        if args.capture:
            capture_local(args.capture, args.directory)
        origin = source(args.directory)
        if args.template:
            print(json.dumps(blank(origin), indent=2, allow_nan=False))
            return 0
        if args.check:
            packet, digest = load(args.check)
            result.update(review(origin, packet), inputSha256=digest)
        elif args.gaps:
            packet, _ = load(args.gaps)
            result.update(gaps(origin, packet))
        elif args.market:
            report, digest = load(args.market)
            result.update(market_summary(origin, report), marketSha256=digest)
        elif args.commitments:
            packet, _ = load(args.commitments)
            check_source(origin, packet)
            result.update(scope="unsigned_references_only", **recovery.commitments(packet["recovery"]))
        else:
            result.update(scope="capture_only", captureSha256=origin["captureSha256"])
    except (OSError, KeyError, ValueError, AttributeError, TypeError, RecursionError, RuntimeError,
            OverflowError, EOFError, IndexError) as error:
        # Never echo raw input, file contents, RPC details or caller-supplied keys.
        result.update(status="incomplete", reason=safe_reason(error))
        print(json.dumps(result))
        return 2
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
