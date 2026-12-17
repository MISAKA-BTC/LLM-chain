"""Offline POSITION diagnostics and historical EVM controls. Pass the audit root E."""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_parent46 import OLD, ROOT_OFFSETS, check_parent
from testnet12_resume_observations import PEERS, digest

MARKET = "4f97d967080ed9318cec4e602c6991039f964c4a1f9ebe566009aa583e94a27d"
DAG = "f20ef8d4c0a4d697ea33f0a9504680752edab4a2fa042345a1cf67363bd3354f"


def load(root):
    data = {}
    for path, pin, count in (("market47/inputs.sha256", MARKET, 13), ("dag12/old47.sha256", DAG, 1)):
        manifest = root / path
        raw = manifest.read_bytes()
        require(sha256(raw).hexdigest() == pin and len(raw.splitlines()) == count, "changed manifest")
        for line in raw.decode().splitlines():
            expected, name = line.split()
            body = (manifest.parent / name).read_bytes()
            require(sha256(body).hexdigest() == expected, "changed " + name)
            data[name] = json.loads(gzip.decompress(body) if name.endswith(".gz") else body)
    return data


def check_points(data, report, probe):
    points, links = report["points"], data["links.json"]
    require(len(points) == 8 and links.keys() == PEERS.keys(), "missing points")
    expected = []
    for parent, (child, daa, root) in points.items():
        proof = data[f"proof-{parent}.gz"]
        header, state = proof["header"], bytes(proof["statePreimage"])
        # The opening is carried by a child. Its own DAA can differ from the parent's.
        require(parent in header["parentsByLevel"][0] and header["daaScore"] >= daa, "wrong parent link")
        roots = {k: state[i:i+64].hex() for k, i in ROOT_OFFSETS.items()}
        ref = dict(root=root, daa=header["daaScore"], work=[355649611200]*2, aux=probe["kernel"]["auxRoot"], onChain=None)
        row = check_parent(proof, child, ref, roots, probe["models"], None)
        expected.append([parent, child, root, row[3]])
        keys = [bytes(r["key"][5:]).hex() for r in proof["rows"] if r["key"][0] == 212]
        require(len(proof["rows"]) == probe["kernel"]["totalRows"] == 125 and len(keys) == 91
                and sorted(keys) == sorted(probe["auxKeys"]) and not any("6e" + m in keys for m in probe["models"]),
                "different MOE3 market inventory")
    for peer, unit in PEERS.items():
        require(links[peer]["unit"] == unit and sorted(links[peer]["rows"]) == sorted(expected), "different opening")

    samples = report["samples"]
    held = [(r["daa"], r["hash"]) for r in samples if r["hold"]]
    require(len(samples) == 27 and all(not r["diff"] for r in samples)
            and held == [(r[0], r[1]) for r in report["held"]] and [d for d, _ in held] == [30439, 30484, 30596],
            "different held samples")
    coverage = {probe["first"], probe["old"]}
    for daa, start, changed, final, flags in report["held"]:
        require(start != changed and points[start][1] == daa and final == (start if daa == 30596 else changed)
                and flags == [True, True], "mixed sample")
        coverage.update((start, changed))
    require(coverage == points.keys(), "held points missing")


def check_position(data, report):
    fleet, previous = data["probe.json"], data["current.json"]
    probe, earlier = fleet["a"], previous["a"]
    tip, old, models = probe["first"], probe["old"], probe["models"]
    require(fleet.keys() == previous.keys() == PEERS.keys() and tip != old and tip == report["evm"]
            and report["points"][tip][1:] == [30671, report["root"]] and report["points"][old][1] == 30670,
            "wrong selected point")
    for peer, unit in PEERS.items():
        row, prior = fleet[peer], previous[peer]
        require(row["unit"] == unit and row["first"] == row["last"] == tip
                and all(row[k] == probe[k] for k in ("old", "models", "rows", "stale", "auxKeys", "kernel"))
                and all(prior[k] == earlier[k] for k in ("a", "b", "markets", "pos", "header")), "different peer")
    require(probe["kernel"]["available"] is True and probe["kernel"]["more"] is False and probe["kernel"]["tipDaa"] == 30671
            and len(set(models)) == len(models) == len(probe["rows"]) == 7 and all(map(digest, models)), "partial query")
    for row in probe["rows"]:
        require((row["parent"], row["root"], row["code"], row["message"], row["retry"]) ==
                (tip, report["root"], "NotFinalized", "entity not found", "AfterStateChange"), "same-parent diagnostic")
    stale = probe["stale"]
    require((stale["parent"], stale["root"], stale["code"], stale["retry"]) ==
            (old, None, "NativeUnavailable", "AfterStateChange"), "old-parent diagnostic")
    check_points(data, report, probe)
    pos = earlier["pos"]
    require(earlier["a"] == earlier["b"] == dict(sink=old, virtualDaaScore=30670)
            and earlier["header"]["hash"] == pos["tipHash"] == old and pos["tipDaa"] == 30670
            and [m["lineId"] for m in earlier["markets"]] == models, "legacy tip")
    opened = [(m["lineId"], m["soldUnits"]) for m in earlier["markets"] if m["opened"]]
    require(opened == [(m["lineId"], m["units"]) for m in pos["positions"]] == [(models[4], 10000), (models[5], 198)]
            and all(p["holdingSinceDaa"] + p["tenureDaa"] == pos["tipDaa"] for p in pos["positions"]), "legacy units")
    return dict(peers=len(fleet), sameParentMissingMarket=len(models)*len(fleet), staleParent=len(fleet),
                sameParentAction="check_market_activation", staleParentAction="refresh_tip_and_repeat_all_reads",
                legacyUnitsByLine=dict(opened), moe3PositionAtoms=None, settlementPending=None,
                heldMixedSamples=len(report["held"]), retryObserved=False)


def check_evm(evm, prior, tip):
    height = hex(112513)
    require(evm["tip"] == evm["after"] == tip, "EVM point changed")
    blocks = {}
    for native, row in evm["byHash"].items():
        key = "0x" + native[:64]
        block = row["response"]["result"]
        require(digest(native) and row["method"] == "eth_getBlockByHash" and row["params"] == [key, False]
                and block["hash"] == key and key not in blocks, "hash query")
        blocks[key] = block
    canonical = {}
    for number, row in evm["byHeight"].items():
        block = row["response"]["result"]
        require(row["method"] == "eth_getBlockByNumber" and row["params"] == [number, False]
                and number == block["number"] and blocks.get(block["hash"]) == block, "height query")
        canonical[number] = block["hash"]
    old, new = "0x" + OLD[:64], canonical[height]
    require(old != new and blocks[old]["number"] == height and blocks[old]["parentHash"] == blocks[new]["parentHash"]
            == canonical[hex(112512)] and blocks[canonical[hex(112514)]]["parentHash"] == new, "wrong fork")
    methods = ["eth_getBalance", "eth_getTransactionCount", "eth_getCode", "eth_getStorageAt"]
    values = ["0x1514c103c7bbb4e0f397", "0x7", "0x", "0x" + "00"*32]
    seen = set()
    for row in evm["balance"] + evm["views"]:
        method, args, response = row["method"], row["params"], row["response"]
        key, strict = args[-1]["blockHash"], args[-1]["requireCanonical"]
        require(key in (old, new) and type(strict) is bool and method in methods
                and args[:-1] == [evm["sender"]] + (["0x0"] if method == methods[-1] else [])
                and (key, strict, method) not in seen, "wrong EVM query")
        seen.add((key, strict, method))
        if key == old and strict:
            require("result" not in response and response["error"]["code"] == -32602
                    and "not on the canonical chain" in response["error"]["message"], "expected canonical refusal")
        else:
            require("error" not in response and response["result"] == values[methods.index(method)], "indexed response")
    require(len(seen) == 16, "incomplete EVM queries")
    rows = prior["rows"]
    require(len({r["hash"] for r in rows}) == len(rows) == 6 and
            {(r["daa"], r["nativeSelected"]) for r in rows} == {(d, s) for d in (30454, 30445, 30299) for s in (True, False)},
            "old EVM coverage")
    for row in rows:
        selected = row["nativeSelected"]
        indexed = selected or row["daa"] == 30454
        expected = values + (values if selected else [-32602]*4) if indexed else (["0x0", "0x0"] + values[2:])*2
        require(row["evmResolved"] is indexed and row["result"] == expected, "old EVM observation")
    return dict(indexedForkHeight=int(height, 16), priorUnindexedOldBranches=2, unindexedStateEstablished=False,
                evmFixVerified=False)


def inspect(data):
    report = data["report.json"]
    return {**check_position(data, report), **check_evm(data["evm.json"], data["evm2-check.json"], report["evm"])}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
