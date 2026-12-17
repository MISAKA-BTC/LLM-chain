"""Re-read a pre-update selected parent on four ordinary T12 services.

The trusted baseline is the SHA256 of a separately retained JSON capture.
Historical state bytes are compared at their original block. Reward counters
are tip-only and are compared across releases only if the tip did not move.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import re

from testnet12_ordinary_service import PORTS, match_services
import testnet12_public_fence_preflight as gate
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe, selected
from testnet12_offline_db_migration import economic_snapshot


def same(left, right):
    def encode(value):
        return json.dumps(value, sort_keys=True, allow_nan=False, separators=(",", ":"))
    return encode(left) == encode(right)


def baseline(raw, expected):
    gate.require(sha256(raw).hexdigest() == expected, "untrusted baseline")
    data = json.loads(raw, object_pairs_hook=gate.unique_object)
    cp, state = data["checkpoint"], data["carriage"]
    gate.require(all(cp[k] == v for k, v in gate.IDENTITY.items()) and
                 all(gate.digest64(cp[k]) for k in ("block", "parent", "utxoCommitment", "palwCommitment")) and
                 cp["block"] != cp["parent"] and gate.uint(cp["daa"]) and gate.uint(cp["blue"]),
                 "wrong original checkpoint")
    gate.require(cp["parentStateRoot"] == cp["palwCommitment"] == state["root"]
                 and state["parent"] == cp["parent"] and gate.uint(state["bytes"]) and 0 < state["bytes"] <= 64 << 20
                 and re.fullmatch("[0-9a-f]{64}", state["sha256"]) and int(state["sha256"], 16),
                 "invalid original carriage")
    return data


def collect(endpoints, services, raw, expected, *, source, binary):
    saved = baseline(raw, expected)
    old = saved["checkpoint"]
    gate.require(set(endpoints) == set(PORTS), "missing ordinary service")
    peers = [endpoints[k] for k in PORTS]
    before = services()
    tip = peers[0].call("getBlockDagInfo")["sink"]

    with ThreadPoolExecutor(4) as pool:
        def read():
            result = observe(peers, tip, map_peers=pool.map, include_selected_daa=True)
            gate.selected_snapshot(result)
            gate.require(all(node["peer"] == before[unit]["service"]["peer"]
                             for unit, node in zip(PORTS, result["nodes"], strict=True)), "wrong unit endpoint")
            return result

        start = read()
        now = start["checkpoint"]
        gate.require(now["daa"] >= old["daa"] and (tip == old["block"] or now["blue"] > old["blue"]),
                     "tip behind retained checkpoint")

        def sample(peer):
            def compare_header():
                header = selected(peer, old["block"])
                gate.require(same(header, {k: old[k] for k in header}), "historical header changed")
            compare_header()
            original = pinned_carriage(peer, old["block"])
            gate.require(same(original, saved["carriage"]), "historical parent bytes changed")
            current = original if tip == old["block"] else pinned_carriage(peer, tip)
            gate.require(current["parent"] == now["parent"] and current["root"] == now["parentStateRoot"],
                         "tip carriage mismatch")
            economics = economic_snapshot(peer, now)
            compare_header()
            return dict(checkpoint=now, carriage=current, economic=economics)

        snapshots = list(pool.map(sample, peers))
        end = read()

    after = services()
    result = match_services(before, after, dict(before=start, after=end), source=source, binary=binary)
    gate.require(same(start["nodes"], end["nodes"]), "changed peer, epoch or virtual DAA")
    gate.require(all(same(snapshots[0], row) for row in snapshots[1:]), "different current state or accounting")
    if tip == old["block"]:
        gate.require(same(snapshots[0]["economic"], saved["economic"]), "same-tip reward accounting changed")
    return dict(**snapshots[0], result=result, baselineSha256=expected, retainedBlock=old["block"],
                retainedDaa=old["daa"], retainedParentSha256=saved["carriage"]["sha256"],
                retainedUtxoCommitment=old["utxoCommitment"], sameTipAccountingCompared=tip == old["block"],
                started=start["observedAt"], finished=end["observedAt"], atomicSnapshot=False,
                fullAssetConservationVerified=False)
