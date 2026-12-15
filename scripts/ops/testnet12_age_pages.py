"""Offline age34 and balances33 cross-check. Pass their common parent directory."""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path
import re

from testnet12_audit_fixtures import read_pinned, require
from testnet12_balances import INPUTS, reconcile
from testnet12_resume_observations import digest

MANIFESTS = {
    "inputs.sha256": "cb0f216ab1a66f3f407625696d3840885d86f221c5ed4ad9da31e63630009c02",
    "pages.sha256": "ec6d11b33dea0da681560bdfb03e1344a46dd6cf03b038df047c0ec3ede64118",
}


def reader(directory):
    pins = {}
    for name, expected in MANIFESTS.items():
        content = (directory / name).read_bytes()
        require(sha256(content).hexdigest() == expected, "changed age34 manifest")
        for line in content.decode().splitlines():
            pin, key = line.split()
            require(key not in pins, "duplicate manifest entry")
            pins[key] = pin

    def read(name):
        raw = (directory / name).read_bytes()
        require(sha256(raw).hexdigest() == pins[name], "changed age34 file " + name)
        return json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)

    return read


def validate_pages(pages, rows):
    used, cursor, count = set(), "", 0
    for i, (index, _, _, n, size, token, following, checksum) in enumerate(pages):
        require(index == i and token == cursor and token not in used, "bad cursor chain")
        require(isinstance(following, str) and (following == "") == (i == len(pages) - 1), "missing or premature end")
        require(type(n) is int and 0 < n <= 1000 and size > 0 and digest(checksum, 64), "bad page metadata")
        used.add(token)
        cursor = following
        count += n
    require(pages and count == len(rows), "truncated rows")
    by_point = {}
    for point, amount, born, coin in rows:
        require(re.fullmatch("[0-9a-f]{128}:(0|[1-9][0-9]*)", point) and point not in by_point,
                "invalid or duplicate outpoint")
        require(type(amount) is int and amount > 0 and type(born) is int and 0 <= born <= 30625
                and type(coin) is bool, "bad output")
        by_point[point] = (amount, born, coin)
    return by_point


def age_group(daa, born, coin):
    age = daa - born
    require(age >= 0, "future output")
    if coin and age < 500:
        return "stasis"
    return "pending" if age < (1000 if coin else 100) else "mature"


def group_summary(entries):
    lines = [f"{pt}|{amount}|{born}|{str(coin).lower()}\n".encode() for pt, (amount, born, coin) in entries.items()]
    return dict(count=len(entries), cb=sum(coin for _, _, coin in entries.values()),
                total=str(sum(amount for amount, _, _ in entries.values())),
                hash=sha256(b"".join(sorted(lines))).hexdigest())


def check_sdk(entries, sdk):
    daa = int(sdk["first"][2])
    for key in ("all", "mature", "pending"):
        subset = {k: v for k, v in entries.items() if key == "all" or age_group(daa, v[1], v[2]) == key}
        reference = sdk[key]
        require(group_summary(subset) == {k: reference[k] for k in ("count", "cb", "total", "hash")},
                "age group differs from SDK")
        normal = {pt: (int(amount), int(born), coin) for pt, amount, born, coin in reference["normal"]}
        require(normal == {pt: row for pt, row in subset.items() if not row[2]}, "ordinary output mismatch")


def check_path(path, verified, pair, checked):
    heads, response = path["heads"], path["response"]
    keys = [head["hash"] for head in heads]
    require(keys[0] == verified["first"] == pair["first"]["tip"][0]
            and keys[-1] == verified["last"] == verified["stable"][0]
            and len(set(keys)) == len(keys) == verified["advance"] + 1, "wrong page path")
    require(not response["removedChainBlockHashes"] and response["addedChainBlockHashes"][:len(keys)-1] == keys[1:],
            "unexpected branch change")
    require(all(head["utxoCommitment"] == verified["root"] == checked["step"][2] for head in heads),
            "different reported UTXO commitment")
    for i, key in enumerate(keys[1:]):
        change = response["chainBlockAcceptedTransactions"][i]
        tx, = change["acceptedTransactions"]
        require(change["chainBlockHeader"]["hash"] == key and keys[i] in heads[i+1]["parentsByLevel"][0]
                and tx["verboseData"]["blockHash"] == keys[i] and not tx["inputs"] and not tx["outputs"],
                "unexpected UTXO change")
    return set(keys)


def inspect(root, wallet_out=None):
    files = {key: read_pinned(root / "balances33" / key, pin) for key, pin in INPUTS.items()}
    prior = reconcile(files)
    pair = files["d/pair.json"]
    client, = pair["client"]["rows"]
    sdk = {row["a"]: row for row in files["d/sdk.json"]["rows"]}
    read = reader(root / "age34")
    verified = read("verified.json")
    anchors = check_path(read("path.gz"), verified, pair, files["checked.json"])
    require(verified["stable"][1] == 30630, "wrong stable virtual DAA")
    fleet = read("fleet.json")
    require(set(fleet) == set("abcd") and all(
        peer["tip"] == peer["end"] == fleet["a"]["tip"] and peer["tip"][0] in anchors and peer["tip"][1] == 30629
        and peer["index"]["available"] is True and peer["index"]["sink"] == peer["tip"][0]
        for peer in fleet.values()), "reservation snapshot off the recorded page branch")
    runs, first, changes = [], {}, 0
    for run, prefix in enumerate(("", "second/")):
        pages, size, seen = 0, 0, set()
        summary = read(prefix + "pages.json")
        require(len(summary) == 4, "missing address")
        for i, (script, addr) in enumerate(files["map.json"].items()):
            capture = read(prefix + f"address{i}.gz")
            require((capture["script"], capture["addr"]) == (script, addr), "address mismatch")
            start, end = capture["start"], capture["end"]
            require(start[0] in anchors and end[0] in anchors, "unknown page anchor")
            changes += start != end
            if run:
                require(start == end == verified["stable"], "unstable second capture")
            metadata = capture["pages"]
            rows = validate_pages(metadata, capture["rows"])
            require(summary[i] == [i, len(metadata), len(rows), start == end, capture["amt"]]
                    and capture["amt"] == int(sdk[addr]["all"]["total"]), "page summary mismatch")
            require(not seen.intersection(rows), "outpoint shared across addresses")
            seen.update(rows)
            pages += len(metadata)
            size += sum(page[4] for page in metadata)
            if not run:
                check_sdk(rows, sdk[addr])
                first[addr] = rows
            else:
                require(first[addr] == rows, "outpoint set changed on repeat read")
        require(len(seen) == verified["rows"] == prior["reportedOutputs"], "missing outputs")
        require(pages == verified["runs"][run]["pages"] and size == verified["runs"][run]["bytes"], "wrong page totals")
        runs.append(pages)
    require(changes == 1, "expected one moving capture")
    # Reclassify at the paired SDK observation, not the page capture point.
    account = first[client["a"]]
    check_sdk(account, client)
    daa = prior["pairDaa"]
    locks = files["locks.json"]
    mature = {pt: amount for pt, (amount, born, coin) in account.items() if age_group(daa, born, coin) == "mature"}
    for peer in locks.values():
        require(set(mature).intersection(peer["items"]) == {pair["first"]["lock"]}, "different mature restriction")
    if wallet_out is not None:
        with wallet_out.open("x") as output:
            json.dump(dict(sink=pair["first"]["tip"][0], daa=daa, script=pair["first"]["accepted"]["outpoints"][0]["scriptHex"],
                           locks=locks["d"]["items"], bond=pair["first"]["lock"], rows=[[pt, *v] for pt, v in account.items()]),
                      output)
    return dict(pages=runs, reservationDaa=fleet["a"]["tip"][1], firstMovingCaptures=changes, stablePageDaa=verified["stable"][1],
                outputsPerRun=verified["rows"], sdkDaa=prior["sdkDaa"], pairedDaa=daa,
                pairedMature=len(mature), pairedAfterRecordedLocksSompi=prior["afterSingleBondSompi"],
                currentSpendabilityChecked=False, rawPageBytesReconstructed=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--wallet-out", type=Path, help="new file for the ignored Rust regression")
    args = parser.parse_args()
    print(json.dumps(inspect(args.root, args.wallet_out), sort_keys=True))
