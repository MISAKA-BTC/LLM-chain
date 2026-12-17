"""Offline fork41 transaction and targeted UTXO comparison. Pass evidence root E.

The old sibling only accepted an empty coinbase. The inverse spend below is
on the replacement path. No actual node restart or IBD is exercised here.
"""
import argparse
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path
import struct

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import COINBASE, digest as fingerprint, source_fees, split
from testnet12_epoch36 import bundle
from testnet12_epoch38_branch import check_block
from testnet12_resume_observations import PEERS, digest
import testnet12_window40_reorg as reorg

INPUTS = "7a79962888c397bda6ac9eb138120c3389d096a995dd28309fef8a55787ebc7c"
LEDGER = "71a668c8395582516097f17161e58fa5f976135345337d680e98b9d2896b46e7"


def load(root):
    folder = root / "fork41"
    data = bundle(folder / "inputs.sha256", INPUTS, 9)
    manifest = (folder / "ledger.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == LEDGER, "changed ledger manifest")
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        raw = (folder / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed ledger file")
        if name == "old-ledger.gz":
            before = data["before.json"]
            require(pin == before["dbSHA"] and len(raw) == before["stored"], "wrong saved ledger")
            data[name] = gzip.decompress(raw)
        else:
            data[name] = json.loads(gzip.decompress(raw))
    return reorg.load(root), data


def entries(raw):
    """Saved outpoint, u32 byte count, write_utxo entry without outpoint."""
    offset = 0
    while offset < len(raw):
        require(offset + 72 <= len(raw), "truncated ledger key")
        key = raw[offset:offset+68]
        size = struct.unpack_from("<I", raw, offset+68)[0]
        offset += 72
        value = raw[offset:offset+size]
        require(len(value) == size and size >= 27 and value[16] in (0, 1)
                and struct.unpack_from("<Q", value, 19)[0] == size-27, "invalid ledger entry")
        yield key, value
        offset += size


def point(tx, index, daa, amount, coinbase, script):
    require(digest(tx) and type(index) is int and index == 0 and type(coinbase) is bool
            and digest(script, 142) and script.startswith("0000"), "wrong target outpoint")
    return (bytes.fromhex(tx) + struct.pack("<I", index),
            struct.pack("<QQ?HQ", daa, amount, coinbase, 0, 69) + bytes.fromhex(script[4:]))


def changes(data):
    batches = data["tail.gz"]["chainBlockAcceptedTransactions"]
    payment = batches[-2]["acceptedTransactions"][1]
    reward = batches[-1]["acceptedTransactions"][0]
    require(len(payment["inputs"]) == len(payment["outputs"]) == len(reward["outputs"]) == 1
            and not reward["inputs"] and reward["subnetworkId"] == COINBASE, "unexpected transaction shape")
    inp = payment["inputs"][0]
    prev, saved = inp["previousOutpoint"], inp["verboseData"]["utxoEntry"]
    spent = point(prev["transactionId"], prev["index"], saved["blockDaaScore"], saved["amount"],
                  saved["isCoinbase"], saved["scriptPublicKey"])

    def created(tx, batch):
        output = tx["outputs"][0]
        return point(tx["verboseData"]["transactionId"], 0, batch["chainBlockHeader"]["daaScore"],
                     output["value"], tx["subnetworkId"] == COINBASE, output["scriptPublicKey"])
    return spent, created(payment, batches[-2]), created(reward, batches[-1])


def check_tail(window, data, obs):
    tail, heads = data["tail.gz"], data["headers.gz"]
    prefix = window["verified-path.gz"]
    keys = prefix["keys"][-13:] + obs["path"]
    batches = tail["chainBlockAcceptedTransactions"]
    require(tail["removedChainBlockHashes"] == [] and tail["addedChainBlockHashes"] == keys
            and len(heads) == len(batches) == 16 and heads[:13] == [b["header"] for b in prefix["extra"]],
            "wrong selected suffix")
    records = prefix["records"][-13:] + window["settled40.json"]["a"]["rows"][obs["prior"]]["acceptedTransactionIds"]
    for key, head, batch, record in zip(keys, heads, batches, records):
        reduced = batch["chainBlockHeader"]
        require(head["hash"] == key == reduced["hash"] == record["acceptingBlockHash"]
                and reduced["parentsByLevel"] == [[1, head["parentsByLevel"][0]]]
                and all(v == head[k] for k, v in reduced.items() if k != "parentsByLevel")
                and [tx["verboseData"]["transactionId"] for tx in batch["acceptedTransactions"]]
                == record["acceptedTransactionIds"], "wrong accepting block or receipt order")
    return batches[-3:]


def check_delta(delta, head, txs, blocks):
    require((delta["h"], delta["daa"], delta["blue"], delta["root"]) ==
            (head["hash"], head["daaScore"], head["blueScore"], head["acceptedIdMerkleRoot"])
            and len(delta["tx"]) == len(txs), "wrong saved step")
    for tx, saved in zip(txs, delta["tx"]):
        src = tx["verboseData"]["blockHash"]
        original = blocks[src]["transactions"]
        inputs = []
        normalized = []
        for inp in tx["inputs"]:
            prev, value = inp["previousOutpoint"], inp["verboseData"]["utxoEntry"]
            inputs.append([value["amount"], value["scriptPublicKey"], prev["transactionId"], prev["index"],
                           value["blockDaaScore"], value["isCoinbase"]])
            normalized.append(dict(inp, verboseData=None))
        require(dict(tx, inputs=normalized) in original, "accepted transaction differs from source")
        require(saved == dict(id=tx["verboseData"]["transactionId"], src=src, sn=tx["subnetworkId"],
                              tag=tx["payload"][:6], ins=inputs,
                              outs=[[o["value"], o["scriptPublicKey"]] for o in tx["outputs"]]),
                "different saved input or output")


def check_blocks(window, data, obs, source):
    prior, old, new, mid, tip = obs["prior"], obs["old"], *obs["path"]
    pairs = {**window["branches40.json"]["a"]["pairs"], **window["last40.json"]["a"]["pairs"]}
    blocks, reports = {}, {}
    for key in (prior, old, new, mid, tip, source):
        block, response = data[key + ".gz"]
        selected = key not in (old, source)
        check_block(block, key, selected)
        head, verbose = block["header"], block["verboseData"]
        if key in pairs:
            require(head == pairs[key]["header"] and verbose["transactionIds"] == pairs[key]["tx"]
                    and verbose["selectedParentHash"] == pairs[key]["parent"], "different fork block")
        require(response["available"] is True and response["blockHash"] == key and response["header"] == head
                and response["collection"] == "classes" and head["palwStateRoot"] ==
                blake2b(bytes(response["statePreimage"]), key=b"misaka-palw/state-v2/state-root/v1").hexdigest(),
                "wrong PALW preimage")
        reports[key] = [key, fingerprint([head, block["transactions"]]), verbose["selectedParentHash"],
                        selected, True, fingerprint(response)]
        blocks[key] = block
    require(source in blocks[mid]["header"]["parentsByLevel"][0] and blocks[source]["header"]["daaScore"] == 30657,
            "wrong fee source")
    return blocks, reports


def amount(value):
    return struct.unpack_from("<Q", value, 8)[0]


def reported_amount(value):
    # The saved total excludes exact model and activation sinks. Both still
    # participate in outpoint accounting and the full UTXO commitment.
    script = value[17:]
    if (len(script) == 85 and script[:12] == struct.pack("<HQBB", 0, 75, 0x6a, 8)
            and script[12:20] in (b"MSKMDL01", b"MSKACT01") and script[20] == 64):
        return 0
    return amount(value)


def replay(data, obs, blocks, targets):
    before, restore = data["before.json"], data["restore.json"]
    spent, change, reward = targets
    wanted = {key for key, _ in targets}
    seen, state, total = set(), {}, 0
    for key, value in entries(data["old-ledger.gz"]):
        require(key not in seen, "duplicate saved outpoint")
        seen.add(key)
        total += reported_amount(value)
        if key in wanted:
            state[key] = value
    count = len(seen)
    require(len(wanted) == 3 and state == dict([spent]) and count == restore["restored"] == 154900,
            "wrong saved target state")
    for name, key in (("before", obs["prior"]), ("old", obs["old"])):
        head = blocks[key]["header"]
        require(before[name] == [key, head["daaScore"], head["utxoCommitment"], total, count, True]
                and before["priorRoot" if name == "before" else "oldRoot"] == head["acceptedIdMerkleRoot"],
                "wrong prior or old balance")
    initial = state.copy()
    steps = [([], []), ([spent], [change]), ([], [reward])]

    def apply(remove, add):
        nonlocal count, total
        for key, value in remove:
            require(state.pop(key, None) == value, "missing or repeated spend")
            total -= reported_amount(value)
            count -= 1
        for key, value in add:
            require(key not in state, "duplicate credit")
            state[key] = value
            total += reported_amount(value)
            count += 1

    require(len(restore["steps"]) == len(steps) and restore["redo"] is True, "missing replay")
    for cycle in range(2):
        for key, (remove, add), row in zip(obs["path"], steps, restore["steps"]):
            apply(remove, add)
            h = blocks[key]["header"]
            require(row == [key, h["daaScore"], h["acceptedIdMerkleRoot"], h["utxoCommitment"], total, count, True],
                    "wrong replay balance or commitment")
        require(state == dict([change, reward]), "wrong target credits")
        if not cycle:
            for remove, add in reversed(steps):
                apply(add, remove)
            require(state == initial and [total, count] == before["old"][3:5], "incomplete target undo")
    return total, count


def check_fleet(window, data, obs, reports, targets):
    fleet, sink = data["fleet.json"], data["restore.json"]["tip"]
    require(fleet.keys() == PEERS.keys() and digest(sink) and sink not in reports, "wrong later sink")
    expected = {}
    for i, (key, value) in enumerate(targets):
        point_id = key[:64].hex() + ":0"
        expected[point_id] = dict(outpoint=point_id, present=i != 0, amount=amount(value) if i else 0,
                                  blockDaaScore=int.from_bytes(value[:8], "little") if i else 0,
                                  isCoinbase=i == 2, scriptHex=value[27:].hex() if i else "", scriptVersion=0)
    for peer, unit in PEERS.items():
        row = fleet[peer]
        reads = row["reads"]
        require(unit == row["unit"] and row["first"] == row["last"] == reads["sink"] == sink
                and reads["available"] is True and reads["virtualDaa"] == 30660
                and row["at"] > window["last40.json"][peer]["at"], "different later read window")
        require(len(row["rows"]) == 6 and {r[0]: r for r in row["rows"]} == reports, "wrong fleet block")
        points = reads["outpoints"]
        require(len(points) == 3 and {r["outpoint"]: r for r in points} == expected, "wrong observed outputs")
        reserves = reads["reserveBalances"]
        require(len(reserves) == 4 and {r["blockHash"] for r in reserves} == {obs["old"], *obs["path"]}
                and all(r["known"] is True and r["balanceSompi"] == 0 for r in reserves), "unknown or nonzero reserve")


def verify(window, data):
    reorg.verify(window)
    obs, before, restore = window["reorg.json"], data["before.json"], data["restore.json"]
    batches = check_tail(window, data, obs)
    payment = batches[1]["acceptedTransactions"][1]
    source = payment["verboseData"]["blockHash"]
    blocks, reports = check_blocks(window, data, obs, source)
    prior, old, new, mid, tip = obs["prior"], obs["old"], *obs["path"]
    require(len(before["new"]) == 3 and data["headers.gz"][-3:] == [blocks[k]["header"] for k in obs["path"]],
            "different full headers")
    check_delta(before["oldDelta"], blocks[old]["header"], blocks[prior]["transactions"], blocks)
    require(before["oldDelta"]["tx"] == before["new"][0]["tx"] and not blocks[prior]["transactions"][0]["outputs"]
            and len(blocks[prior]["transactions"]) == 1, "old branch has effects")
    for key, batch, delta in zip(obs["path"], batches, before["new"]):
        check_delta(delta, blocks[key]["header"], batch["acceptedTransactions"], blocks)
    require(not blocks[new]["transactions"][0]["outputs"] and len(blocks[source]["transactions"]) == 2,
            "wrong source or sibling coinbase")
    targets = changes(data)
    amounts = [amount(value) for _, value in targets]
    fees, members = source_fees([payment], set())
    share, paid = split(fees)
    require(amounts == restore["amounts"] == [4216382406, 4215347331, 931568]
            and fees == {source: 1035075} and members == {source: [obs["ids"][2]]}
            and restore["fee"] == fees[source] and paid == {source: amounts[2]}, "wrong fee split")
    payload = bytes.fromhex(blocks[source]["transactions"][0]["payload"])
    require(payload[16:19] == bytes([0, 0, 69]) and payload[19:88] == targets[2][1][27:],
            "payment does not match fee source")
    check_fleet(window, data, obs, reports, targets)
    total, count = replay(data, obs, blocks, targets)
    return dict(removed=old, accepting_blocks=[dict(hash=k, ids=[r["id"] for r in d["tx"]])
                for k, d in zip(obs["path"], before["new"])], fee_source=source,
                input_sompi=amounts[0], replacement_sompi=amounts[1], worker_sompi=amounts[2],
                fee_sompi=fees[source], fee_remainder_sompi=share, later_sink=restore["tip"],
                later_virtual_daa=30660, peers=len(PEERS), later_known_zero_reserves_per_peer=4,
                replayed_count=count, replayed_total_sompi=total, target_undo_redo=True,
                palw_preimages_matched=len(blocks), old_branch_spend_undo_tested=False,
                utxo_commitment_recomputed=False, palw_replayed=False, settlement_frontier_verified=False,
                node_restart_verified=False, ibd_verified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(*load(parser.parse_args().root)), sort_keys=True))
