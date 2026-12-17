"""Read a T12 ordinary release target on the selected chain, without authorizing an update."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import sha256
import json
from pathlib import Path

import testnet12_public_fence_preflight as gate
from testnet12_public_fence_preflight import require
from testnet12_public_fence_observe import WsRpc, observe, selected


def target(profile, origin, expected):
    require(sha256(profile).hexdigest() == gate.PROFILE_SHA256, "wrong_profile")
    require(sha256(origin).hexdigest() == expected, "wrong_capture")
    parsed = [json.loads(raw, object_pairs_hook=gate.unique_object) for raw in (profile, origin)]
    report = gate.release_selected_candidate(*parsed)
    return report["selectedCheckpoint"], report["candidateDaa"]


def chain(peer, origin, tip, goal):
    """Use selected-chain RPC pages. The DAA can stay constant or jump across the target."""
    head, end = origin["block"], tip["block"]
    first = selected(peer, head)
    require(all(origin[k] == v for k, v in first.items()), "changed_origin")
    route, seen = [head], {head}
    while route[-1] != end:
        page = peer.call("getVirtualChainFromBlock", dict(startHash=route[-1],
                         includeAcceptedTransactionIds=False, minConfirmationCount=None))
        added = page["addedChainBlockHashes"]
        require(page["removedChainBlockHashes"] == [] and type(added) is list and added, "missing_selected_page")
        for block in added:
            require(gate.digest64(block) and block not in seen and route[-1] != end, "invalid_selected_path")
            seen.add(block)
            route.append(block)
        require(len(route) - 1 <= tip["blue"] - origin["blue"], "impossible_blue_distance")

    # A direct parent must have a smaller Blue score. All four peers must
    # return the same ordered path and independently select the same edge.
    result = dict(added=len(route) - 1, selectedPathSha256=sha256(bytes.fromhex("".join(route))).hexdigest(),
                  edge=None)
    if tip["daa"] < goal:
        return result

    low, high = 0, len(route) - 1
    left, right = first, selected(peer, end)
    require(all(tip[k] == v for k, v in right.items()), "changed_tip")
    while high - low > 1:
        mid = (low + high) // 2
        row = selected(peer, route[mid])
        require(row["parent"] == route[mid - 1] and left["blue"] < row["blue"] < right["blue"]
                and left["daa"] <= row["daa"] <= right["daa"], "inconsistent_selected_path")
        if row["daa"] < goal:
            low, left = mid, row
        else:
            high, right = mid, row
    require(left["daa"] < goal <= right["daa"] and left["blue"] < right["blue"]
            and right["parent"] == left["block"], "wrong_target_edge")
    result["edge"] = dict(parent=left, child=right)
    return result


def collect(peers, profile, origin, expected):
    start, goal = target(profile, origin, expected)
    require(len(peers) == 4, "four_peers_required")
    sink = peers[0].call("getBlockDagInfo")["sink"]
    with ThreadPoolExecutor(4) as pool:
        def read(block):
            report = observe(peers, block, map_peers=pool.map, include_selected_daa=True, include_parent_daa=True)
            cp = report["checkpoint"]
            require(all(row["sink"] == sink for row in report["nodes"]), "tip_changed")
            # The common tip may be newer than the historical edge being read.
            require(all(cp[k] == value for k, value in gate.IDENTITY.items())
                    and cp["block"] == block and cp["parentStateRoot"] == cp["palwCommitment"], "wrong_profile_or_state")
            return report

        before = read(sink)
        at, identities, _ = gate.selected_snapshot(before)
        cp = before["checkpoint"]
        require(cp["daa"] >= start["daa"], "tip_behind_origin")
        paths = list(pool.map(lambda p: chain(p, start, cp, goal), peers))
        require(all(p == paths[0] for p in paths), "different_selected_path")
        edge = paths[0]["edge"]
        if edge:
            crossing = read(edge["child"]["block"])
            require(all(crossing["checkpoint"][k] == v for k, v in edge["child"].items())
                    and crossing["checkpoint"]["parentDaa"] == edge["parent"]["daa"]
                    and [(p["peer"], p["importEpoch"]) for p in crossing["nodes"]] ==
                        [(p["peer"], p["importEpoch"]) for p in before["nodes"]], "different_crossing")
        after = read(sink)
        now, final, _ = gate.selected_snapshot(after)
        require(at <= now and identities == final and cp == after["checkpoint"]
                and [p["peer"] for p in before["nodes"]] == [p["peer"] for p in after["nodes"]],
                "changed_tip_or_import")
    return dict(diagnosticOnly=True, activationAllowed=False, deploymentAuthorized=False, binaryUpdateVerified=False,
                originSha256=expected, originBlock=start["block"], originDaa=start["daa"], targetDaa=goal,
                reached=edge is not None, matchingPeers=4, before=before, after=after, **paths[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--origin", type=Path, required=True)
    parser.add_argument("--origin-sha256", required=True)
    args = parser.parse_args()
    try:
        require(len(set(args.ports)) == 4 and all(0 < p < 65536 for p in args.ports), "invalid_ports")
        with ExitStack() as stack:
            peers = [stack.enter_context(closing(WsRpc(port=p, timeout=90))) for p in args.ports]
            report = collect(peers, args.profile.read_bytes(), args.origin.read_bytes(), args.origin_sha256)
        print(json.dumps(report, sort_keys=True, allow_nan=False))
        return 0 if report["reached"] else 1
    except (OSError, RuntimeError, ValueError, KeyError, TypeError, IndexError, AttributeError, OverflowError, RecursionError) as error:
        print(json.dumps(dict(diagnosticOnly=True, activationAllowed=False, deploymentAuthorized=False,
                              status="observation_failed", error=type(error).__name__)))
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
