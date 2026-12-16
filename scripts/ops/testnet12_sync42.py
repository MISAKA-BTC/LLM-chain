"""Offline T12-RPC-026 replay. Supply E containing sync42 and window40.

The continuation archive has hashes and response digests only. It does not
include another full V1/V2 pair or a new confirmation threshold.
"""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_epoch35_fees import COINBASE, digest as receipt_digest
from testnet12_resume_observations import PEERS, digest
from testnet12_window40_reorg import REORG, accepted_root

MANIFEST = "3644983e94d15423e6a23ef5ba17266a4efbbf6dca18f47898e2c46f5637655e"
LIMITS = (0, 10, 11, 12)


def load(root):
    folder = root / "sync42"
    raw = (folder / "inputs.sha256").read_bytes()
    require(sha256(raw).hexdigest() == MANIFEST, "changed sync42 manifest")
    data = {}
    for line in raw.decode().splitlines():
        pin, name = line.split()
        require(name not in data and Path(name).name == name, "bad fixture name")
        body = (folder / name).read_bytes()
        require(sha256(body).hexdigest() == pin, "changed " + name)
        if name.endswith(".gz"):
            data[name] = json.loads(gzip.decompress(body))
        elif name.endswith(".json"):
            data[name] = json.loads(body)
        else:
            data[name] = body.decode()
    data["fork"] = read_pinned(root / "window40/reorg.json", REORG)
    return data


def prefix_length(blues, sink, minimum):
    """Mirror the service's saturating Blue-score subtraction and tail removal."""
    require(type(minimum) is int and minimum >= 0, "invalid minimum")
    size = len(blues)
    while minimum and size and max(0, sink - blues[size-1]) <= minimum:
        size -= 1
    return size


def apply_delta(chain, removed, added):
    """Model a local chain suffix, with a retained common ancestor at its base."""
    result = chain.copy()
    for block in removed:
        require(len(result) > 1 and block == result[-1], "wrong removal order")
        result.pop()
    for block in added:
        require(block not in result, "duplicate addition")
        result.append(block)
    return result


def initial(data):
    fork = data["fork"]
    full, v1 = data["v2-0.gz"]
    path, batch = full["addedChainBlockHashes"], full["chainBlockAcceptedTransactions"]
    headers = [r["chainBlockHeader"] for r in batch]
    require(len(set(path)) == len(path) == 8 and path[:3] == fork["path"]
            and [h["hash"] for h in headers] == path and all(map(digest, path)), "wrong selected suffix")
    blues = [h["blueScore"] for h in headers]
    require(blues == sorted(set(blues)) and (blues[-1], headers[-1]["daaScore"]) == (125594, 30661)
            and (blues[1], headers[1]["daaScore"]) == (125583, 30658)
            and blues[-1] - blues[1] == 11, "wrong Blue boundary")
    receipts, ids = [], []
    for i, (row, parent) in enumerate(zip(batch, [fork["prior"], *path[:-1]])):
        h, txs = headers[i], row["acceptedTransactions"]
        require(parent in h["parentsByLevel"][0][1] and txs and txs[0]["subnetworkId"] == COINBASE
                and txs[0]["verboseData"]["blockHash"] == parent, "wrong selected parent receipt")
        txids = [t["verboseData"]["transactionId"] for t in txs]
        if i:
            require(accepted_root(headers[i-1]["acceptedIdMerkleRoot"], txids) == h["acceptedIdMerkleRoot"],
                    "wrong chained receipt root")
        receipts.append(dict(acceptingBlockHash=path[i], acceptedTransactionIds=txids))
        ids.extend(txids)
    require(len(ids) == len(set(ids)) == 11 and ids[:4] == fork["ids"] and fork["oldCoin"] not in ids
            and v1["acceptedTransactionIds"] == receipts, "wrong receipt order or old coinbase")
    hashes = [receipt_digest(r) for r in batch]
    probes = []
    for n in LIMITS:
        size = prefix_length(blues, blues[-1], n)
        v2, v1 = data[f"v2-{n}.gz"]
        require(v1["removedChainBlockHashes"] == v2["removedChainBlockHashes"] == [fork["old"]]
                and v1["addedChainBlockHashes"] == v2["addedChainBlockHashes"] == path[:size]
                and v1["acceptedTransactionIds"] == receipts[:size]
                and v2["chainBlockAcceptedTransactions"] == batch[:size], "wrong V1/V2 boundary or receipt")
        probes.append(dict(n=n, added=path[:size], removed=[fork["old"]], blue=blues[:size],
                           hashes=hashes[:size], ids=receipts[:size], v1match=True))
    require([len(p["added"]) for p in probes] == [8, 2, 1, 1], "wrong cutoff counts")
    return probes


def reconcile(data):
    probes = initial(data)
    fork, fleet, later = data["fork"], data["fleet.json"], data["continued.json"]
    require(fleet.keys() == later.keys() == PEERS.keys(), "incomplete fleet")
    full = probes[0]
    path, hashes = full["added"], full["hashes"]
    tip, advanced = path[-1], later["a"]["end"]
    require(digest(advanced) and advanced not in [fork["prior"], fork["old"], *path], "tip did not advance")
    # 11 and 12 have the same returned tail. Only two distinct restarts were captured.
    prefixes = {p["added"][-1]: p for p in probes[1:]}
    log = [f"{tip} 8 11 11"] + [f'{p["n"]} {len(p["added"])} {p["added"][-1][:12]}' for p in probes]
    for label, unit in PEERS.items():
        first, resumed = fleet[label], later[label]
        require(first["unit"] == resumed["unit"] == unit and first["first"] == first["last"] == tip
                and first["at"] < resumed["at"] and resumed["start"] == resumed["end"] == advanced,
                "mixed peer or observation point")
        require(len(first["probes"]) == len(probes) and all(
            actual["v1match"] is True and {k: actual[k] for k in expected} == expected
            for actual, expected in zip(first["probes"], probes)), "peer boundary mismatch")
        pages = resumed["out"]
        require(len(pages) == len(prefixes) == 2 and {r["cursor"] for r in pages} == prefixes.keys(),
                "must resume at each returned tail")
        for page in pages:
            prefix = prefixes[page["cursor"]]
            chain = apply_delta([fork["prior"], fork["old"]], prefix["removed"], prefix["added"])
            require(chain[-1] == page["cursor"] and page["removed"] == [] and
                    apply_delta(chain, page["removed"], page["added"]) == [fork["prior"], *path, advanced],
                    "skipped or repeated block on resume")
            joined = prefix["hashes"] + page["hashes"]
            require(len(joined) == 9 and joined[:-1] == hashes and digest(joined[-1], 64)
                    and joined[-1] == later["a"]["out"][0]["hashes"][-1], "changed continuation receipt digest")
        log.append(f'{label} {advanced[:10]} {advanced[:10]} {len(path)}')
    require(sorted(data["verified.log"].splitlines()) == sorted(log), "wrong recorded summary")
    return dict(peers=len(PEERS), removedFirst=[fork["old"]], sink=tip, sinkBlue=125594,
                target=path[1], targetBlue=125583, targetBlueDistance=11,
                boundaries=[dict(minConfirmationCount=p["n"], added=len(p["added"]), returnedTail=p["added"][-1])
                            for p in probes], acceptedIds=11, resumedFrom=list(prefixes), advancedSink=advanced,
                originalSuffixBlocks=8, joinedSuffixBlocks=9, continuationBodiesVerified=False,
                multiRemovalObserved=False, settlementVerified=False, candidateNodeVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(load(parser.parse_args().root)), sort_keys=True))
