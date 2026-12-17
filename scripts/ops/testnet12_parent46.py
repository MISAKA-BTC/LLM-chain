"""Offline parent46 / clock45 join. Pass E. These are the same 21 submissions.

The Job anchor names a header-bound protocol job. This does not timestamp a
worker invocation, or identify a worker invocation across separate log streams.
"""
import argparse
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path
import struct

import testnet12_clock45 as clock45
from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import digest as fingerprint
from testnet12_epoch38_branch import check_block
from testnet12_resume_observations import PEERS, digest

OPENINGS = "f05f244493a294f95af1c6f067ec64e35a92a292830532f5841981833bb33171"
PIN = "f68dbc9ddfcb19f725c37a1053cd66e0604fc81c2b825579e941c1d3a408a301"
OLD = ("5bc3de7aa5ed8f5869d6b6ddd06ec183aab575be043a3beb14b23d49af6b967d"
       "06bceed7d076867486d33ed1318255c6ab1f2df1727c60dbfa7a24c96e09ec8a")
ROOT_OFFSETS = dict(alg=130, target=194, claims=1023, aux=2662, registry=3334)


def load(root):
    folder = root / "parent46"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == PIN, "wrong parent46 manifest")
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        require(name == Path(name).name and name not in data, "invalid input name")
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed parent46 file")
        data[name] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw) if raw else None
    require(len(data) == 43 and data["pq.json"] is None, "wrong parent46 coverage")
    manifest = (folder / "openings.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == OPENINGS, "changed reference manifest")
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        require(name in data["result.json"]["refs"] and name not in data, "wrong reference")
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed opening")
        data[name] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)
    return clock45.load(root), data


def keyed(domain, body):
    return blake2b(body, key=domain).digest()


def sized(raw):
    return len(raw).to_bytes(8, "little") + raw


def header_bytes(h, pre_pow, *, heartbeat=False):
    # Hash the expanded v2 RPC parents. The heartbeat fixture has no commitment bytes.
    algo = 8 if heartbeat else 6
    require(h["version"] == 2 and h["powAlgoId"] == algo and h["palwStateRoot"] != "0"*128, "unexpected header format")
    if heartbeat:
        require(not pre_pow and h["palwCommitment"] == [], "unexpected heartbeat commitment")
    levels = h["parentsByLevel"]
    raw = struct.pack("<HQ", 2, len(levels))
    for parents in levels:
        require(parents and all(map(digest, parents)), "bad parents")
        raw += struct.pack("<Q", len(parents)) + bytes.fromhex("".join(parents))
    raw += bytes.fromhex(h["hashMerkleRoot"] + h["acceptedIdMerkleRoot"] + h["utxoCommitment"])
    raw += struct.pack("<QIQBQQ", 0 if pre_pow else h["timestamp"], h["bits"], 0 if pre_pow else h["nonce"],
                       algo, h["daaScore"], h["blueScore"])
    raw += sized(bytes.fromhex(h["blueWork"]).lstrip(b"\0"))
    raw += bytes.fromhex(h["pruningPoint"] + h["evmPayloadHash"] + h["evmCommitmentRoot"]
                         + h["overlayCommitmentRoot"] + h["palwStateRoot"])
    return raw if pre_pow or heartbeat else raw + sized(bytes(h["palwCommitment"]))


def job_ticket(h):
    # palw_attempt_v2.rs: challenge binds time and nonce. The lottery binds the
    # template and 2^22 nonce bucket, with the challenge zeroed in the priced view.
    raw = bytes(h["palwCommitment"])
    require(len(raw) == 7897 and raw[:6] == b"PAV2\x06\x00", "wrong PAV2 capture")
    pre = keyed(b"BlockPrePowHash64", header_bytes(h, True))
    position = raw[6:70] + pre
    owner = raw[134:266]
    challenge = keyed(b"misaka-palw/attempt-v2/challenge/v1", position + struct.pack("<QQ", h["timestamp"], h["nonce"]) + owner)
    require(challenge == raw[70:134], "challenge differs from header")
    anchor = keyed(b"misaka-palw/base0/rc-job-anchor/v1", position + owner + struct.pack("<Q", h["nonce"] >> 22))
    view = raw[4:70] + bytes(64) + raw[134:3266]
    commitment = keyed(b"misaka-palw/attempt-v2/execution-commitment/v3", anchor + sized(view))
    ticket = keyed(b"misaka-palw/attempt-v2/class-ticket/v3", commitment)
    return anchor, int.from_bytes(ticket[:16], "little")


def check_parent(response, parent, report, roots, models, on_chain):
    head, state = response["header"], bytes(response["statePreimage"])
    require(response["available"] is True and response["collection"] == "kernel-aux-v32"
            and response["blockHash"] == head["hash"] == parent and head["daaScore"] == report["daa"]
            and report["onChain"] is on_chain, "wrong parent selection")
    require(len(state) == 8703 and state[:2] == b"\x16\x00" and state[2583:2598] == b"kernel-route/v1"
            and keyed(b"misaka-palw/state-v2/state-root/v1", state).hex() == head["palwStateRoot"] == report["root"]
            and all(state[i:i+64].hex() == roots[k] for k, i in ROOT_OFFSETS.items()), "wrong parent state root")
    require(state[3462:3476] == b"work_target/v1" and
            [int.from_bytes(state[i:i+16], "little") for i in (3476, 3492)] == report["work"] ==
            [355649611200, 355649611200], "wrong committed work or floor")
    # native_aux_opening_root_v32 orders by (table, raw key), not the encoded key length.
    rows = response["rows"]
    accumulator = blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    accumulator.update(len(rows).to_bytes(8, "little"))
    keys = []
    for row in rows:
        key, value = bytes(row["key"]), bytes(row["value"])
        require(len(key) >= 5 and len(key)-5 == int.from_bytes(key[1:5], "little"), "invalid aux key")
        keys.append((key[0], key[5:]))
        accumulator.update(key + len(value).to_bytes(4, "little") + value)
    require(keys == sorted(set(keys)) and accumulator.hexdigest() == roots["aux"] == report["aux"], "wrong aux opening")
    # common_admission.rs checks LIVE_HEAD, historical v, and genesis z.
    require((212, b"mad2-authority") not in keys and all(
        (212, prefix + bytes.fromhex(model)) not in keys
        for model in models for prefix in (b"MAD2/live/", b"v", b"z")), "unexpected admission record")
    return [parent, head["daaScore"], head["palwStateRoot"], fingerprint(response), on_chain]


def class_inventory(proof, roots):
    head, state = proof["header"], bytes(proof["statePreimage"])
    require(proof["available"] is True and proof["blockHash"] == head["hash"] and proof["collection"] == "classes"
            and keyed(b"misaka-palw/state-v2/state-root/v1", state).hex() == head["palwStateRoot"]
            and all(state[i:i+64].hex() == roots[k] for k, i in ROOT_OFFSETS.items()), "wrong inventory opening")
    rows = [(bytes(r["key"]), bytes(r["value"])) for r in proof["rows"]]
    require(len(rows) == 7 and [k for k, _ in rows] == sorted({k for k, _ in rows}) and
            all(len(k) == 64 for k, _ in rows), "invalid class inventory")
    raw = sized(b"classes") + len(rows).to_bytes(8, "little") + b"".join(sized(k)+sized(v) for k, v in rows)
    require(keyed(b"misaka-palw/state-v2/collection/v1", raw).hex() == roots["alg"], "wrong class root")
    return {key.hex(): value for key, value in rows}


def class_rows(data, result, models):
    inventory, earlier = (data[name] for name in result["refs"])
    proof = inventory["proof"]
    roots = result["roots"]
    classes = class_inventory(proof, roots)
    reference = dict(daa=earlier["header"]["daaScore"], root=earlier["header"]["palwStateRoot"],
                     aux=roots["aux"], work=[355649611200]*2, onChain=None)
    check_parent(earlier, earlier["blockHash"], reference, roots, models, None)
    return classes


def verify(clock, data):
    clock45.verify(clock)
    result, fleet = data["result.json"], data["fleet.json"]
    path = {b["chainBlockHeader"]["hash"] for b in clock["series.gz"]}
    candidates = {r[0]: (r[1], r[3]) for r in clock["fleet.json"]["a"]["records"]}
    headers = {h["hash"]: h for h in clock["headers.gz"]}
    parents = {p for _, p in candidates.values()}
    require(len(parents) == 14 and parents - path == {OLD} and parents == result["parents"].keys(),
            "wrong old or selected parent set")
    models = {v["classId"] for v in clock["summary.json"]["report"].values()}
    classes = class_rows(data, result, models)
    expected = {p: check_parent(data[p+".gz"], p, result["parents"][p], result["roots"], models, p in path)
                for p in parents}
    require(fleet.keys() == PEERS.keys(), "wrong peer set")
    for key, unit in PEERS.items():
        peer = fleet[key]
        require(peer["unit"] == unit and len(peer["rows"]) == 14 and {r[0]: r for r in peer["rows"]} == expected,
                "wrong parent observation")
    attempts = result["attempts"]
    require(len(attempts) == 21 and {r["block"] for r in attempts} == candidates.keys(), "wrong submission coverage")
    anchors, old_kinds = set(), []
    distinct_states = 0
    for row in attempts:
        block = row["block"]
        claim, parent = candidates[block]
        full = data["tx-" + block + ".gz"]
        check_block(full, block, False)
        h, v = full["header"], full["verboseData"]
        require(h == headers[block] and keyed(b"BlockHash64", header_bytes(h, False)).hex() == block,
                "wrong submitted header")
        raw = bytes(h["palwCommitment"])
        require(v["selectedParentHash"] == row["parent"] == parent and row["claim"] == claim
                and row["onOldParent"] is (parent == OLD) and v["blockKind"] == row["kind"]
                and row["model"] == raw[134:198].hex() and row["model"] in models
                and row["bond"] == raw[198:262].hex() + ":" + str(int.from_bytes(raw[262:266], "little")),
                "wrong job linkage")
        distinct_states += h["palwStateRoot"] != result["parents"][parent]["root"]
        require(classes[row["model"]][:64] == raw[2926:2990], "wrong Job artifact")
        anchor, ticket = job_ticket(h)
        require(anchor not in anchors and row["ticket"] == str(ticket) and row["target"] == str(2**128-1)
                and ticket <= int(row["target"]), "duplicate job or wrong ticket")
        anchors.add(anchor)
        if parent == OLD:
            old_kinds.append(row["kind"])
    require(sorted(old_kinds) == ["FALLBACK", "REAL"], "wrong old-parent submissions")
    return dict(peers=len(PEERS), parents=len(parents), selected_parents=13, old_parent=OLD,
                old_parent_submissions=len(old_kinds), selected_parent_submissions=len(attempts)-len(old_kinds),
                submissions_already_in_clock45=len(attempts), distinct_job_anchors=len(anchors),
                tickets_within_reported_target=len(anchors), parent_headers_missing_admission_records=len(parents),
                distinct_child_parent_roots=distinct_states, evaluated_parent_state_verified=False,
                ticket_target_commitment_matched=True,
                target_rows_verified=False, signature_verified=False, worker_invocations_matched=False,
                authorization_at_inference_start_verified=False, consensus_acceptance_inferred=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(*load(parser.parse_args().root)), sort_keys=True))
