"""Capture the independent RC3 archive pin needed by t12-market-close.

Supply the stopped tip hash or a historical checkpoint for a rehearsal.
No DB access, RPC writes, profile generation or signing.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
from pathlib import Path

from palw_fleet_pin import identity, observe, selected
from testnet12_first_lead_history import RC3, document, same
from testnet12_public_fence_preflight import digest64, require, uint


def capture(peers, expected, tip):
    require(digest64(tip) and len(peers) == len(expected) == 4
            and len({node["peer"] for node in expected}) == 4
            and all(uint(node["importEpoch"]) and all(node[k] == v for k, v in RC3.items())
                    for node in expected), "expected four pinned RC3 peers")

    def child(peer):
        page = peer.call("getVirtualChainFromBlock", dict(startHash=tip, includeAcceptedTransactionIds=False,
                                                          minConfirmationCount=None))
        added = page["addedChainBlockHashes"]
        require(page["removedChainBlockHashes"] == [] and isinstance(added, list) and added
                and digest64(added[0]) and added[0] != tip, "missing selected child or reorganization")
        return added[0]

    def checkpoint(block):
        result = observe(peers, block, map_peers=pool.map, include_selected_daa=True, include_parent_daa=True)
        point = result["checkpoint"]
        require(all(same({k: node[k] for k in pin}, pin)
                    for node, pin in zip(result["nodes"], expected, strict=True)), "peer or import changed")
        require(digest64(point["parentStateRoot"]) and point["parentStateRoot"] == point["palwCommitment"]
                and digest64(point["utxoCommitment"]) and digest64(point["parent"])
                and point["parent"] != block and point["daa"] > 0 and point["blue"] > 0,
                "inconsistent header and reconstructed parent")
        return point

    with ThreadPoolExecutor(max_workers=4) as pool:
        children = list(pool.map(child, peers))
        require(len(set(children)) == 1, "different selected children")
        block = children[0]
        parent, successor = checkpoint(tip), checkpoint(block)
        require(successor["parent"] == tip and successor["parentDaa"] == parent["daa"]
                and successor["blue"] > parent["blue"] and parent["parent"] != block,
                "not the immediate selected child")

        def confirm(peer, pin):
            require(child(peer) == block, "selected child changed")
            for point in (parent, successor):
                current = selected(peer, point["block"])
                require(all(same(point[k], v) for k, v in current.items()), "selected header changed")
            require(same(identity(peer), pin), "peer or import changed")

        list(pool.map(confirm, peers, expected))

    # The tip header commits to its *parent*. The next selected block is
    # the independent witness for the state retained at the stopped tip.
    pin = dict(RC3, **{k: parent[k] for k in ("block", "parent", "daa", "blue", "utxoCommitment", "parentStateRoot")},
               vestingStateRoot=successor["parentStateRoot"])
    return dict(pin=pin, child=successor, observers=expected, archiveMatched=False,
                lifetimeNonUseConfirmed=False, deploymentAuthorized=False, signingAuthorized=False)


def main():
    from testnet12_public_fence_observe import WsRpc
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    parser.add_argument("--pins", type=Path, required=True)
    parser.add_argument("--tip", required=True)
    parser.add_argument("--pin-out", type=Path, required=True)
    args = parser.parse_args()
    expected = document(args.pins.read_bytes())["peers"]
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        result = capture(peers, expected, args.tip)
    with args.pin_out.open("x") as stream:
        json.dump(result["pin"], stream, sort_keys=True, allow_nan=False)
    print(json.dumps(result, sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
