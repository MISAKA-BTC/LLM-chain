#!/usr/bin/env python3
"""Collect one closed auction order and its owner's POSITION on four isolated peers."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess

from misaka_wrpc_json import WsRpc
from protected_claim_observation import consensus_params_id, hash64, require, unsigned
from testnet12_tx_observations import read_generation


def check(view, position, order_id, params):
    selected, root = hash64(view["selected"]), hash64(view["root"])
    snap = view["auction"]
    require(view["paramsId"] == params and snap["requestedId"] == order_id, "wrong profile or order")
    order = snap["order"]
    require(order["status"] == "closed" and type(order["buy"]) is bool, "no terminal order")
    hash64(order["owner"])
    quantity, filled = unsigned(order["lots"]), unsigned(order["filledLots"])
    require(0 < filled <= quantity, "expected a positive fill")
    cash = unsigned(order["releasedSompi"])
    atoms = order["releasedAtoms"]
    require(isinstance(atoms, str) and atoms.isascii() and atoms.isdigit()
            and str(int(atoms)) == atoms, "invalid POSITION refund")
    atoms = unsigned(int(atoms), 128)
    require(atoms == 0 if order["buy"] else cash == 0, "wrong refund asset")
    clearing = order["clearing"]
    for k in ("receipt", "block", "model", "inputRoot", "fillsRoot"):
        hash64(clearing[k])
    require(unsigned(clearing["period"]) < unsigned(snap["period"])
            and unsigned(clearing["priceSompi"]) > 0, "premature or zero price")
    require(unsigned(clearing["crossedLots"]) + unsigned(clearing["poolLots"]) >= filled,
            "fill exceeds total")
    unsigned(clearing["burnSompi"])
    unsigned(clearing["creatorSompi"])
    require(position["parent"] == selected and position["root"] == root
            and position["model"] == clearing["model"], "POSITION on another branch")
    require(position["quantityProfile"] == "MOE3" and position["decimals"] == 8, "wrong unit")
    def number(name):
        value = position[name]
        require(isinstance(value, str) and value.isascii() and value.isdigit()
                and str(int(value)) == value, "invalid POSITION integer")
        return unsigned(int(value), 128)
    require(number("inventoryAtoms") + number("holderAtoms") + number("retiredAtoms") == number("issuedAtoms")
            and number("balanceAtoms") <= number("holderAtoms")
            and number("seedFloorSompi") <= number("realSompi"), "supply or reserve mismatch")
    number("nextNonce")
    number("allowanceAtoms")
    number("virtualSompi")


def collect(args, pair):
    borsh, wire = pair
    conn = WsRpc("127.0.0.1", wire)
    try:
        identity = conn.call("getInfo")["p2pId"]
        start = read_generation(conn)
        require(start[2:] == (args.genesis, args.params), "unmatched chain")
        cmd = [str(args.cli.resolve(strict=True)), "--network", "devnet-1", "--rpc", f"127.0.0.1:{borsh}"]
        for name in ("paid_devnet_profile", "common_role_release_v2", "tb1_generation_rules",
                     "gc2_isolated_profile", "gc2_capacity", "minimal_gc2_activation"):
            if values := getattr(args, name):
                require(all(not s.startswith("-") for s in values), "invalid parameter")
                cmd.extend(["--"+name.replace("_", "-"), *values])
        cmd.extend(["palw", "auction-status", "--order", args.order])
        view = json.loads(subprocess.check_output(cmd, timeout=60))
        require(view["selected"] == start[1], "CLI selected another parent")
        order = view["auction"]["order"]
        model = hash64(order["clearing"]["model"])
        owner = hash64(order["owner"])
        position = conn.call("getMoe3Position", dict(parent=start[1], model=model, owner=owner,
                                                    spender=owner, bondTxid="", bondIndex=0))
        check(view, position, args.order, args.params)
        require(start == read_generation(conn) and identity == conn.call("getInfo")["p2pId"],
                "node, selected state or import changed during observation")
        return dict(peer=identity, stamp=start[0], order=view, position=position, ports=pair)
    finally:
        conn.close()


def compare(rows):
    require(len(rows) == 4 and all(isinstance(r["peer"], str) and r["peer"] for r in rows)
            and len({r["peer"] for r in rows}) == 4, "need four distinct peer IDs")
    for name in ("order", "position"):
        require(len({json.dumps(row[name], sort_keys=True) for row in rows}) == 1,
                "inconsistent "+name)
    return {"scope": "one selected order and POSITION only", "observations": rows}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--peer", type=int, action="append", nargs=2, metavar=("BORSH_PORT","JSON_PORT"), required=True)
    for flag in ("genesis", "order", "params"):
        p.add_argument("--"+flag, required=True)
    for name in ("paid-devnet-profile", "common-role-release-v2", "tb1-generation-rules",
                 "gc2-isolated-profile", "gc2-capacity", "minimal-gc2-activation"):
        p.add_argument("--"+name, nargs=3 if name=="paid-devnet-profile" else 2,
                       required=name in ("paid-devnet-profile", "gc2-isolated-profile", "minimal-gc2-activation"))
    args = p.parse_args()
    hash64(args.order)
    hash64(args.genesis)
    consensus_params_id(args.params)
    ports = {v for pair in args.peer for v in pair}
    require(len(args.peer)==4 and len(ports)==8 and all(0<v<65536 for v in ports), "invalid peer ports")
    with ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(lambda pair: collect(args, pair),args.peer))
    print(json.dumps(compare(rows), sort_keys=True))


if __name__ == "__main__":
    main()
