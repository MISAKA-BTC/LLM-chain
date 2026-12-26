"""Re-read the selected ancestry between two CLI observations on one T12 node."""
from hashlib import sha256

from palw_fleet_pin import identity, selected
from testnet12_mad2_payments import canonical, require


def trace(rpc, reader, start, end):
    who = identity(rpc)
    require(sha256(who["peer"].encode()).hexdigest() == reader["peerSha256"]
            and who["importEpoch"] == reader["importEpoch"], "different staging reader")
    key = end["block"]
    path = []
    for _ in range(512):
        point = selected(rpc, key)
        if path:
            require(point["daa"] <= path[-1]["daa"] and point["blue"] < path[-1]["blue"],
                    "invalid selected parent order")
        path.append(point)
        if key == start["block"]:
            break
        require(point["blue"] > start["blue"], "baseline is not an ancestor")
        key = point["parent"]
    require(path[-1]["block"] == start["block"], "staging interval exceeds trace limit")
    for expected, point in ((start, path[-1]), (end, path[0])):
        require(canonical({k: v for k, v in expected.items() if k != "parentDaa"}) == canonical(point),
                "checkpoint changed")
        if "parentDaa" in expected:
            require(selected(rpc, point["parent"])["daa"] == expected["parentDaa"], "parent DAA changed")
    require(selected(rpc, end["block"]) == path[0] and identity(rpc) == who, "unstable staging reader")
    return dict(edges=len(path)-1, pathSha256=sha256(canonical(path)).hexdigest())
