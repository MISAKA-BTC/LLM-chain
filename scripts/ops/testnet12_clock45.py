"""Offline T12-MINER-002 / MAD-020. Supply E containing clock45 and window40.

The stable allocation read is later than the submissions. Neither a cache event
nor a submission establishes the instant of the first inference operation.
"""
import argparse
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path
from statistics import median

from testnet12_audit_fixtures import require
from testnet12_epoch35 import BASE_MODEL
from testnet12_epoch35_fees import COINBASE, digest as fingerprint
from testnet12_epoch_observations import CARVE
from testnet12_resume_observations import PEERS, digest
from testnet12_window40_draw import HEADERS
from testnet12_window40_reorg import accepted_root

MANIFEST = "c1a1e80c007355e71c60e9805448aa46ea7ea06ebdf62b0abb73917851b840a9"
COUNTERS = {"b": (2512, 16, 13), "c": (711, 5, 4)}


def load(root):
    folder = root / "clock45"
    raw = (folder / "all.sha256").read_bytes()
    require(sha256(raw).hexdigest() == MANIFEST, "wrong manifest")
    data = {}
    for line in raw.decode().splitlines():
        pin, name = line.split()
        require(name == Path(name).name and name not in data, "invalid input name")
        body = (folder / name).read_bytes()
        require(sha256(body).hexdigest() == pin, "changed clock45 file")
        data[name] = json.loads(gzip.decompress(body) if name.endswith(".gz") else body)
    prior = (root / "window40/submissions.gz").read_bytes()
    require(len(data) == 12 and sha256(prior).hexdigest() == HEADERS, "wrong overlap inputs")
    data["prior"] = json.loads(gzip.decompress(prior))
    return data


def root_after(parent, ids):
    if len(ids) not in (3, 4):
        return accepted_root(parent, ids)
    require(digest(parent) and all(map(digest, ids)) and len(set(ids)) == len(ids), "invalid accepted-ID batch")
    # consensus/core/src/merkle.rs pads the last pair with a zero right leaf.
    def pair(a, b):
        return blake2b(a+b, key=b"AcceptedIdMerkleBranchHash64").digest()
    x, y, z, *right = sorted(map(bytes.fromhex, ids))
    return pair(bytes.fromhex(parent), pair(pair(x, y), pair(z, right[0] if right else bytes(64)))).hex()


def selected(data):
    series, summary = data["series.gz"], data["summary.json"]
    require(len(series) == 55, "wrong epoch prefix")
    path, transactions = [], set()
    for i, block in enumerate(series):
        head, txs = block["chainBlockHeader"], block["acceptedTransactions"]
        parent = txs[0]["verboseData"]["blockHash"]
        require(digest(head["hash"]) and head["hash"] not in path and head["daaScore"] == 30640 + i//2
                and txs[0]["subnetworkId"] == COINBASE and parent in head["parentsByLevel"][0][1]
                and (not i or parent == path[-1]), "wrong selected parent")
        ids = [tx["verboseData"]["transactionId"] for tx in txs]
        require(all(map(digest, ids)) and len(set(ids)) == len(ids) and transactions.isdisjoint(ids),
                "duplicate accepted transaction")
        if i:
            previous = series[i-1]["chainBlockHeader"]["acceptedIdMerkleRoot"]
            require(root_after(previous, ids) == head["acceptedIdMerkleRoot"], "wrong chained accepted-ID root")
        path.append(head["hash"])
        transactions.update(ids)
    tip, daa, parents = summary["tip"]
    require((tip, daa) == (path[-1], 30667) and tip in parents and len(transactions) == summary["accepted"] == 67
            and summary["root"] == series[-1]["chainBlockHeader"]["acceptedIdMerkleRoot"], "wrong selection summary")
    return path, fingerprint(series)


def allocation(row, tip, count):
    epoch = dict(index=17, startDaa=30640, sumA="0", accruedSompi=CARVE*count)
    require(row["tipBlock"] == tip and row["nowDaa"] == (30667 if count == 54 else 30668)
            and row["epoch"] == epoch and row["nextAllocationEpochDaa"] == 31360
            and row["kind"] == "palwModelAllocation" and row["engine"] is True
            and row["fence"]["status"] == "active" and row["fence"]["allocationEpoch"] == 17
            and row["baseAttemptBudgetModel"] == BASE_MODEL and row["baseAttemptHasBlockRoom"] is True
            and row["blockUnitsPerBlock"] == 1_000_000 and row["allocationRollPending"] is False
            and row["modelCount"] == 0 and row["models"] == [] and row["truncated"] is False,
            "wrong allocation or BASE room")
    return epoch


def admission(data, tip, cls):
    row = data[cls + "-first.gz"]
    model = row["model"]
    require(row["kind"] == "palwMad2Admission" and row["selectedBlock"] == tip
            and row["selectedDaa"] == 30667 and row["nowDaa"] == 30668
            and row["authority"] is None and row["authorityEnrolled"] is False
            and model["model"] == cls and model["authorized"] is False and model["miningAuthorized"] is False
            and model["selectedAllocationEpoch"] == 17 and model["selectedEpochAllocation"] is None
            and model["nextAllocationBoundaryDaa"] == 31360, "wrong mining authorization")
    return [cls, tip, 30667, False, False, fingerprint(row)]


def intervals(times):
    return [round((b-a)/1_000_000, 4) for a, b in zip(times, times[1:])]


def producer(data, key, headers, previous):
    counter, n, fresh = COUNTERS[key]
    raw, report = data[key + ".json"], data["summary.json"]["report"][key]
    events, cls = raw["rows"], report["classId"]
    require(raw["unit"] == PEERS[key] and digest(cls) and digest(raw["sha"], 64)
            and report["n"] == n and report["new"] == fresh, "wrong producer")
    order = ["io", "number", "submit"]
    if key == "c":
        order = ["decode", "return", *order, "cache"]
    require([r[2] for r in events] == order*n and all(a[0] <= b[0] for a, b in zip(events, events[1:])),
            "wrong monotonic event order")
    require([r[3] for r in events if r[2] == "number"] == list(range(counter, counter+n)), "wrong submission counter")
    submits = [r for r in events if r[2] == "submit"]
    gaps = intervals([r[0] for r in submits])
    cache = intervals([r[0] for r in events if r[2] == "cache"])
    require(report["submitInterval"] == [min(gaps), round(median(gaps), 5), max(gaps)]
            and report["cacheIntervals"] == cache
            and report["decodeSec"] == [r[5] for r in events if r[2] == "decode"]
            and report["ioMiB"] == [r[3] for r in events if r[2] == "io"], "wrong event measurements")
    pairs = []
    for _, _, _, short, block, claim in submits:
        require(block in headers and digest(claim) and short == claim[:16], "unknown submission")
        header = headers[block]
        raw = bytes(header["palwCommitment"])
        # Fixed PAV2 v6 framing in this capture. attempt_id_v2 covers the unsigned Borsh bytes.
        require(len(raw) == 7897 and raw[:6] == b"PAV2\x06\x00" and raw[134:198].hex() == cls
                and int.from_bytes(raw[266:270], "little") == 2592
                and int.from_bytes(raw[3266:3270], "little") == 4627, "wrong submission class or framing")
        unsigned = raw[4:3266]
        require(blake2b(len(unsigned).to_bytes(8, "little") + unsigned,
                        key=b"misaka-palw/attempt-v2/attempt-id/v1").hexdigest() == claim, "wrong attempt ID")
        if block in previous:
            require(header == previous[block], "changed overlapping header")
        pairs.append((block, claim))
    require(sum(block not in previous for block, _ in pairs) == fresh, "wrong overlap")
    return pairs, dict(submissions=n, new=fresh, submission_seconds=report["submitInterval"],
                       cache_seconds=cache, decode_seconds=report["decodeSec"])


def refusals(view, classes, before):
    require(view["verdict"].keys() == COUNTERS.keys() and sorted(view["classes"]) == sorted(classes.values())
            and digest(view["hash"], 64), "wrong refusal classes")
    # These are positional summaries. They do not carry individual block hashes.
    logs = 0
    for key, cls in classes.items():
        rows = view["verdict"][key]
        labels = ["Block", "merged blue"] if key == "b" else ["merged blue"]
        require(len(rows) == COUNTERS[key][1], "missing refusal")
        previous = 0
        # verdict.json stores the number of lines but a *set* of labels.
        # All four nodes report three lines for the fifth b submission.
        for i, (count, (at, kind, prefix), recorded) in enumerate(rows):
            expected_count = 3 if key == "b" and i == 4 else len(labels)
            require(previous < at < before*1_000_000 and prefix == cls[:16] and kind == labels[0]
                    and recorded == labels and count == expected_count, "wrong refusal summary")
            previous = at
            logs += count
    require(logs == 38 and view["n"] == 38, "wrong refusal log coverage")


def verify(data):
    path, series_hash = selected(data)
    summary = data["summary.json"]
    require(summary["report"].keys() == COUNTERS.keys(), "wrong report coverage")
    classes = {k: summary["report"][k]["classId"] for k in COUNTERS}
    require(classes["b"] == BASE_MODEL and classes["c"] != BASE_MODEL, "confused classes")
    for key in classes:
        require(summary["report"][key]["missing"] == dict.fromkeys(PEERS, []), "reported missing refusal")
    headers = {h["hash"]: h for h in data["headers.gz"]}
    prior = {h["hash"]: h for h in data["prior"]}
    require(len(headers) == len(data["headers.gz"]) == 21 and len(prior) == len(data["prior"]) == 77
            and len(headers.keys() | prior.keys()) == 94 and headers.keys().isdisjoint(path), "wrong block coverage")
    submissions, timing = [], {}
    for key in classes:
        pairs, timing[key] = producer(data, key, headers, prior)
        submissions.extend(pairs)
    require({b for b, _ in submissions} == headers.keys() and len({c for _, c in submissions}) == 21,
            "duplicate block or claim")
    early, stable, verdict, scans = (data[k + ".json"] for k in ("fleet", "first", "verdict", "path"))
    require(all(x.keys() == PEERS.keys() for x in (early, stable, verdict, scans)), "missing peer")
    tip = path[-1]
    auth = [admission(data, tip, cls) for cls in sorted(classes.values())]
    allocation(data["alloc.gz"], path[-2], 54)
    require(allocation(stable["a"]["alloc"], tip, 55) == summary["epoch"], "wrong summary epoch")
    for peer, unit in PEERS.items():
        first, final, scan = early[peer], stable[peer], scans[peer]
        require(first["unit"] == final["unit"] == scan["unit"] == verdict[peer]["unit"] == unit
                and first["start"] < first["end"] < final["start"] < final["end"] < scan["at"]
                and scan["sha"] == series_hash and scan["n"] == len(path), "wrong peer or scan")
        # Earlier requests crossed a tip change. Seat5 saw the previous allocation.
        require(first["first"][:2] == [path[-3], 30666]
                and first["last"][:2] == [path[-2] if peer == "b" else tip, 30667]
                and first["alloc"] == fingerprint(data["alloc.gz"] if peer == "b" else final["alloc"]),
                "wrong moving observation")
        require(final["first"] == final["last"] == summary["tip"] and final["alloc"] == stable["a"]["alloc"]
                and final["ad"] == auth, "different stable authorization view")
        require(len(first["records"]) == len(final["q"]) == 21, "wrong lookup coverage")
        for i, ((block, claim), row, lookup) in enumerate(zip(submissions, first["records"], final["q"])):
            h = headers[block]
            now = 30667 if peer == "b" or i < 18 else 30668
            require(row[:3] == [block, claim, fingerprint(h)] and row[3] in h["parentsByLevel"][0]
                    and row[:7] == early["a"]["records"][i][:7] and row[4:] == [False, True, False, now]
                    and lookup == [block, claim, True, False, 30668], "different Claim or header lookup")
        settlement = final["settlement"]
        require(settlement["available"] is True and settlement["settled"] is False and settlement["depth"] == 0
                and settlement["daaScore"] == 30654 and settlement["sinkDaa"] == 30667, "wrong settlement observation")
        refusals(verdict[peer], classes, first["start"])
    return dict(peers=4, selected=tip, selected_daa=30667, now_daa=30668, epoch=summary["epoch"],
                engine=True, base_block_room=True, allocated_models=0, mining_authorized_classes=0,
                selected_blocks=55, accepted_transactions=67, submissions=21, overlapping=4, union=94,
                timings=timing, registered_claims_at_lookup=0, refusal_summaries_per_peer=21,
                classified_log_lines_per_peer=38, source_log_lines_per_peer=38,
                refusal_hash_join_verified=False, signature_verified=False, authorization_at_job_start_verified=False,
                first_inference_intervals=None, six_hundred_second_goal_verified=False, dag_color=None,
                existing_duties_verified=False, authorized_restart_verified=False, candidate_worker_verified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(verify(load(parser.parse_args().root)), sort_keys=True))
