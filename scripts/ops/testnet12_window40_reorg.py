"""Compare archived T12 virtual-chain RPC responses. Pass the parent of window40.

Header commitments are observable. The archive contains no restored database,
UTXO set or PALW state from which to reconstruct those two commitments.
"""
import argparse
from datetime import datetime
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_epoch35_fees import digest as response_digest
from testnet12_epoch36 import bundle
from testnet12_resume_observations import PEERS, digest
from testnet12_window40 import utc
from testnet12_window40_draw import HEADERS

MANIFEST = "7b060a738db354f661932941f9ced6bd855187ff9aceb4b4ed401a6b9d6529a4"
REORG = "300a2608f63a1dab0d40ba167e22eca099ad3682698ea2d5696818acb6f3e16d"
PATH = "ae89fa209327d99f6b21f7f9911b3a0395e010b29db2120ee43be6598d54d502"


def load(root):
    folder = root / "window40"
    data = bundle(folder / "chain.sha256", MANIFEST, 10)
    data["reorg.json"] = read_pinned(folder / "reorg.json", REORG)
    raw = (folder / "verified-path.gz").read_bytes()
    require(sha256(raw).hexdigest() == PATH, "changed verified path")
    data["verified-path.gz"] = json.loads(gzip.decompress(raw))
    raw = (folder / "submissions.gz").read_bytes()
    require(sha256(raw).hexdigest() == HEADERS, "changed draw headers")
    data["submissions.gz"] = json.loads(gzip.decompress(raw))
    return data


def accepted_root(parent, ids):
    # consensus/core/src/merkle.rs::chained_accepted_id_root. Hash64 sorts
    # lexicographically. Only one- and two-leaf receipts occur in this suffix.
    require(digest(parent) and len(ids) in (1, 2) and all(map(digest, ids))
            and len(set(ids)) == len(ids), "unsupported accepted-ID batch")

    def branch(pair):
        return blake2b(pair, key=b"AcceptedIdMerkleBranchHash64").digest()

    leaves = bytes.fromhex("".join(sorted(ids)))
    return branch(bytes.fromhex(parent) + (leaves if len(ids) == 1 else branch(leaves))).hex()


def check_history(data, prior, first_branch):
    path, summary = data["verified-path.gz"], data["summary.json"]
    keys, rows, extra = path["keys"], path["records"], path["extra"]
    require(len(keys) == len(set(keys)) == 760 and all(map(digest, keys))
            and keys[-1] == summary["end"] == prior and keys[0] == summary["first"]
            and [r["acceptingBlockHash"] for r in rows] == keys[1:]
            and len(rows) == summary["n"] == 759, "wrong anchor path")
    ids = [tx for row in rows for tx in row["acceptedTransactionIds"]]
    require(len(ids) == len(set(ids)) == summary["ids"] == 933 and all(map(digest, ids)),
            "wrong anchor receipts")
    require(len(extra) == summary["fresh"] == 13, "wrong header suffix")
    for i, block in enumerate(extra, -13):
        h, v = block["header"], block["verboseData"]
        require(v["hash"] == h["hash"] == keys[i] and v["isChainBlock"] is True
                and keys[i-1] == v["selectedParentHash"] in h["parentsByLevel"][0], "disconnected suffix")
        if i > -13:
            parent = extra[i-1]
            batch = rows[i]["acceptedTransactionIds"]
            require(parent["verboseData"]["transactionIds"] == batch
                    and accepted_root(parent["header"]["acceptedIdMerkleRoot"], batch) == h["acceptedIdMerkleRoot"],
                    "wrong historical accepted root")
    require([(row["t"], row["h"]) for row in data["deferred.json"]] ==
            [(daa, keys[i]) for daa, i in zip((30651, 30653, 30655, 30657), (-14, -10, -6, -2))],
            "wrong deferred observation points")
    pin = response_digest(rows)
    total = missed = gaps = 0
    for peer, unit in PEERS.items():
        a, monitor = data["anchor.json"][peer], data["precise-17h.json"][peer]
        w, stats = monitor["watch"], summary["hosts"][peer]["watch"]
        require(unit == a["unit"] == monitor["unit"] and stats[:4] ==
                [w["successful"], w["rows"], w["gaps"], w["maxGap"]] and stats[-1] == w["selectedEnd"]
                and datetime.fromisoformat(w["last"]).timestamp() < data["edges40.json"][peer]["at"],
                "different monitoring window")
        total += w["rows"]
        missed += w["rows"] - w["successful"]
        gaps += w["gaps"]
        require(a["header"] == extra[-1]["header"] and a["parent"] == keys[-2] and a["first"] == keys[0]
                and a["end"] == prior and a["digest"] == pin and a["n"] == len(rows) and a["ids"] == len(ids)
                and a["pages"] == [[keys[0], 702, keys[702]], [keys[702], 58, first_branch[peer]]],
                "wrong prefix or extra page tip")
    require((total, missed, gaps) == (summary["total"], summary["errors"], summary["gaps"]) == (4076, 8, 9),
            "wrong monitoring totals")
    return extra[-1], set(ids)


def delta(row, removed, added, batches):
    expected = [dict(acceptingBlockHash=h, acceptedTransactionIds=batches[h]) for h in added]
    require(row["removedChainBlockHashes"] == removed and row["addedChainBlockHashes"] == added
            and row["acceptedTransactionIds"] == expected, "wrong virtual chain delta or accepting block")


def verify(data):
    obs = data["reorg.json"]
    prior, old, new, path, ids = (obs[k] for k in ("prior", "old", "new", "path", "ids"))
    require(len(path) == 3 and path[0] == new and len(ids) == 4 and ids[1] == obs["newCoin"],
            "wrong replacement path")
    identities = [prior, old, *path, *ids, obs["oldCoin"], obs["root"]]
    require(all(map(digest, identities)) and len(set(identities)) == len(identities), "confused identities")
    submitted = {h["hash"] for h in data["submissions.gz"]}
    require(len(submitted) == 77 and submitted.isdisjoint([prior, old, *path]), "confused draw submissions")
    mid, tip = path[1:]
    batches = {old: ids[:1], new: ids[:1], mid: ids[1:3], tip: ids[3:]}
    first_branch = {peer: old if peer == "b" else new for peer in PEERS}
    edges, again, branches, settled, last = (data[k + "40.json"] for k in ("edges", "again", "branches", "settled", "last"))
    require(all(view.keys() == PEERS.keys() for view in
                (edges, again, branches, settled, last, data["anchor.json"], data["precise-17h.json"],
                 data["summary.json"]["hosts"])), "wrong peer coverage")
    anchor, previous_ids = check_history(data, prior, first_branch)
    require(not previous_ids.intersection([*ids, obs["oldCoin"]]), "repeated earlier transaction")
    require(obs["at"] == [view["b"]["at"] for view in (edges, again, settled)], "wrong observation times")
    for peer, first in first_branch.items():
        a = data["anchor.json"][peer]
        require(edges[peer]["at"] < a["started"] <= a["checked"] < again[peer]["at"] < branches[peer]["at"]
                < settled[peer]["at"] < last[peer]["at"], "out-of-order peer observations")
        for view in (edges, again, settled):
            sink, rows = view[peer]["sink"], view[peer]["rows"]
            require(rows.keys() == {prior, old, new}, "missing delta query")
            if view is settled:
                require(sink == tip, "wrong settled sink")
                delta(rows[prior], [], path, batches)
                delta(rows[old], [old], path, batches)
                delta(rows[new], [], path[1:], batches)
            else:
                require(sink == first, "wrong initial branch")
                delta(rows[prior], [], [first], batches)
                delta(rows[first], [], [], batches)
                if first == old:
                    require(set(rows[new]) == {"error"} and "cannot find header " + new in rows[new]["error"],
                            "missing header must not be treated as an empty delta")
                else:
                    delta(rows[old], [old], [new], batches)
        for view, expected in ((branches, mid if peer == "b" else tip), (last, tip)):
            report = view[peer]
            require(report["before"] == report["after"] == expected and report["virtual"] == 30659
                    and report["pairs"] == view["a"]["pairs"], "changed sink or different peer headers")

    base, tail = branches["a"]["pairs"], last["a"]["pairs"]
    require(base.keys() == {prior, old, new} and tail.keys() == {mid, tip}, "wrong header coverage")
    pairs = {**base, **tail}
    require(base[prior]["header"] == anchor["header"] and base[prior]["tx"] == anchor["verboseData"]["transactionIds"]
            and base[prior]["tx"] == ids[:1] and base[prior]["parent"] == anchor["verboseData"]["selectedParentHash"]
            and base[prior]["on"] is True, "wrong shared parent")
    for h, parent, daa in ((old, prior, 30658), (new, prior, 30658), (mid, new, 30658), (tip, mid, 30659)):
        block = pairs[h]
        head = block["header"]
        require(head["hash"] == h and head["daaScore"] == daa and block["on"] is (h != old)
                and block["parent"] == parent in head["parentsByLevel"][0]
                and len(block["tx"]) == 1 and digest(block["tx"][0])
                and digest(head["utxoCommitment"]) and digest(head["palwStateRoot"]), "wrong branch header")
        require(head["acceptedIdMerkleRoot"] ==
                accepted_root(pairs[parent]["header"]["acceptedIdMerkleRoot"], batches[h]), "wrong accepted root")
    require(base[old]["tx"] == [obs["oldCoin"]] and base[new]["tx"] == [obs["newCoin"]]
            and tail[mid]["tx"] == ids[3:] and tail[tip]["tx"][0] not in identities
            and old in tail[mid]["header"]["parentsByLevel"][0], "wrong coinbase or merge parent")
    left, right = base[old]["header"], base[new]["header"]
    require(all(left[k] == right[k] for k in ("acceptedIdMerkleRoot", "utxoCommitment", "palwStateRoot"))
            and left["hashMerkleRoot"] != right["hashMerkleRoot"], "wrong sibling commitments")
    require(tail[tip]["header"]["palwStateRoot"] == obs["root"] != left["palwStateRoot"],
            "wrong terminal PALW root")
    return dict(peers=len(PEERS), unrelated_draw_headers=len(submitted), initial_old_peers=1, header_not_found_reads=2,
                seat5_observed_utc=list(map(utc, obs["at"])), removed=[old], added=path,
                accepted_by_block=[batches[h] for h in path], old_coin_in_delta=False,
                accepted_roots_recomputed=dict(prefix_suffix=12, branch=4),
                header_commitments=[dict(block=h, utxo=pairs[h]["header"]["utxoCommitment"],
                                         palw=pairs[h]["header"]["palwStateRoot"]) for h in [prior, old, *path]],
                utxo_set_reconstructed=False, palw_state_replayed=False, restart_verified=False,
                independent_transaction_id_recomputation=False, ledger_undo_redo_verified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(load(parser.parse_args().root)), sort_keys=True))
