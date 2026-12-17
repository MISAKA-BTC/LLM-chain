"""Read-only replay of 17 public BASE refusals, through the selected tip at 31697."""
import gzip
import json
from pathlib import Path
import sys

from testnet12_audit_fixtures import require
from testnet12_build_history import checkpoint, fingerprint
from testnet12_epoch38_branch import check_block
from testnet12_parent46 import (ROOT_OFFSETS, check_parent, class_inventory, header_bytes,
                               job_ticket, keyed, sized)
from testnet12_parent46_signatures import attempt_id, verify_witness
from testnet12_work_refusals import report as refusal_report


def snapshot(rows, model):
    require(len(rows) == len({r["who"]["peer"] for r in rows}) == 3, "duplicate peer")
    views = []
    for r in rows:
        tip, f, inv = r["tip"], r["facts"], r["inventory"]
        require(r["who"] == r["after"] and r["before"] == r["end"] == [tip["block"], 31697]
                and f["chainPoint"] == tip["block"] and tip["daa"] == f["daaScore"] == inv["tipDaa"] == 31697,
                "unstable observation")
        reason = (f"the model registry admits no new claim of this class now [class {model} has no common model "
                  "mining authorization: MAD2 authority is not enrolled at the selected parent]")
        require(f["available"] and f["bondKnown"] and f["isBaseClass"] and f["classId"] == model
                and f["notReadyReason"] == reason and int(f["classTarget"]) == 2**128-1, "wrong admission")
        locks = f["lockedBondOutpoints"]
        require(inv["available"] and inv["bondKnown"] and inv["role"] == "executor"
                and model in inv["bondCapableClasses"] and inv["bondPubkey"] == f["bondRegisteredPubkey"]
                and inv["bond"] in locks and locks == sorted(set(locks)) and inv["bondSlashed"] == 0
                and inv["bondRetiringSinceDaa"] is None, "wrong bond")
        require(inv["truncated"] is inv["vestingOnlyTruncated"] is False and inv["claims"] == inv["vestingOnlyRows"] == [],
                "incomplete or populated inventory")
        # Reservations and local storage directories are node-specific.
        shared = {k: v for k, v in f.items() if k not in ("lockedBondOutpoints", "palwRetentionDir")}
        views.append(fingerprint([tip, shared, inv, r["details"]]))
    require(len(set(views)) == 1, "different snapshots")
    return views[0]


def bond_key(proof, state, bond):
    require(proof["available"] and proof["collection"] == "bonds" and bytes(proof["statePreimage"]) == state,
            "wrong bond opening")
    pairs = [(bytes(r["key"]), bytes(r["value"])) for r in proof["rows"]]
    require(len(dict(pairs)) == len(pairs) and all(len(k) == 68 for k, _ in pairs), "invalid bond keys")
    data = sized(b"bonds") + len(pairs).to_bytes(8, "little") + b"".join(sized(k)+sized(v) for k, v in pairs)
    require(keyed(b"misaka-palw/state-v2/collection/v1", data) == state[2:66], "wrong bond root")
    tx, index = bond.split(":")
    value = dict(pairs)[bytes.fromhex(tx) + int(index).to_bytes(4, "little")]
    require(len(value) == 2817 and int.from_bytes(value[:4], "little") == 2592, "wrong key framing")
    return value[4:2596].hex()


def selected_path(blocks, tip):
    path = {}
    for i, b in enumerate(blocks):
        h = b["header"]
        check_block(b, h["hash"], True)
        require(keyed(b"BlockHash64", header_bytes(h, False, heartbeat=True)).hex() == h["hash"], "wrong heartbeat hash")
        parent = b["verboseData"]["selectedParentHash"]
        require(parent not in path and (not i or parent == blocks[i-1]["header"]["hash"])
                and b["verboseData"]["blockKind"] == "LEGACY_HEARTBEAT", "broken selected path")
        path[parent] = h
    require(len(path) == 28 and checkpoint(blocks[-1]) == tip, "wrong selected endpoint")
    return path


def replay(row, blocks, path, opening):
    f, inv = row["facts"], row["inventory"]
    model, bond = f["classId"], inv["bond"]
    attempts, jobs, siblings = set(), set(), []
    for j, (key, b) in enumerate(blocks.items()):
        h = b["header"]
        sibling = path[b["verboseData"]["selectedParentHash"]]
        require(sibling["hash"] != key and sibling["palwStateRoot"] == h["palwStateRoot"], "different sibling state")
        require(keyed(b"BlockHash64", header_bytes(h, False)).hex() == key, "wrong candidate hash")
        p = opening(j, "kernel-aux-v32")
        require(p["header"] == h, "different opening header")
        state = bytes(p["statePreimage"])
        roots = {n: state[o:o+64].hex() for n, o in ROOT_OFFSETS.items()}
        meta = dict(daa=h["daaScore"], root=h["palwStateRoot"], aux=roots["aux"], work=[355649611200]*2, onChain=False)
        check_parent(p, key, meta, roots, [model], False)
        if not j:
            first = state
            c, bonds = opening(j, "classes"), opening(j, "bonds")
            require(c["header"] == bonds["header"] == h and bonds["blockHash"] == key, "unrelated opening")
            entry = class_inventory(c, roots)[model]
            require(len(entry) == 92 and entry[72] == 1 and entry[81:91] == bytes(10)
                    and entry[:64].hex() == f["artifactRoot"], "wrong class entry")
            registered = bond_key(bonds, state, bond)
            require(registered == inv["bondPubkey"], "registered key changed")
        # Reuse the two collection openings only while both committed roots match.
        require(first[2:66] == state[2:66] and first[130:194] == state[130:194], "collection changed")
        anchor, ticket = job_ticket(h)
        raw = bytes(h["palwCommitment"])
        claim = attempt_id(raw[4:3266]).hex()
        require(entry[:64] == raw[2926:2990] and ticket <= int(f["classTarget"]), "wrong artifact or ticket")
        verify_witness(raw, registered, claim, model, bond)
        attempts.add(claim)
        jobs.add(anchor)
        siblings.append((key, sibling["hash"], h["palwStateRoot"]))
    require(len(attempts) == 17 and row["details"] == dict.fromkeys(
        attempts, dict(available=True, found=False, nowDaa=31698, viewJson="")), "wrong attempt observations")
    return dict(distinctAttempts=len(attempts), distinctJobAnchors=len(jobs), matchingSelectedSiblings=len(siblings),
                siblingPairsSha256=fingerprint(sorted(siblings)), attemptsSha256=fingerprint(sorted(attempts)))


def report(folder):
    a, d = folder/"auth288", folder/"route287"
    work = refusal_report(d, "rewards-1797547036713630000.json")
    require(work["disqualifiedBlockSha256"] == "ad0f25bcd06002d708414a9309675b4538fca5b9a8f091854a245751af15ec11"
            and work["journalFactsSha256"] == "ab59f38197c08a7aceb7cda4b92b6ea5204cfc65f55175a8003051706136fefe",
            "wrong refusal interval")
    rows = json.loads((a/"auth-1797547431105436000.json").read_bytes())
    shared = snapshot(rows, work["classId"])
    results = []
    for i, r, unit in zip((0, 1, 3), rows, work["units"], strict=True):
        peer = json.loads((d/f"peer{i}.json").read_bytes())
        require(r["who"] == peer["identity"] and r["unit"] == unit == peer["unit"], "wrong peer")
        chain = peer["blocks"] + json.loads((a/f"extend{i}.json").read_bytes())
        path = selected_path(chain, r["tip"])
        def opening(j, name):
            with gzip.open(a/f"open-{i}-{j}-{name}.json.gz") as src:
                return json.load(src)
        candidates = json.loads((d/"refused0.json").read_bytes())  # collection order used for all three
        results.append(dict(replay(r, candidates, path, opening), selectedPathSha256=fingerprint(chain)))
    require(all(x == results[0] for x in results), "different replay")
    require(results[0]["selectedPathSha256"] == "c5a002e40ec16fd23b145e07c656fa60b97cfa31e2791e6053f03391a77c838b"
            and shared == "d2c645fd03154a8a6f530af35a4066d035b7593ab95a6c3f4e7c54b6b7a0844f", "wrong capture")
    return dict(results[0], units=work["units"], selectedTip=rows[0]["tip"], heartbeatBlocks=28,
                classId=work["classId"], snapshotSha256=shared, signaturesVerified=17, authorityPresent=False,
                attemptDetailsFoundAt31698=0, originIdentified=False, executionVerified=False)


if __name__ == "__main__":
    print(json.dumps(report(Path(sys.argv[1])), indent=2))
