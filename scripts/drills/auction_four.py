#!/usr/bin/env python3
"""Compare a single fill or replay a full single-market auction on four isolated peers."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import time

from auction_stage import collect_stage, check_stage, replay_stage
from auction_round import canonical, verify_capture, verify_pair
from auction_payments import verify_payments
from auction_mdc import trial, verify_credit
from misaka_wrpc_json import WsRpc
from protected_claim_observation import block_read, chain_read, consensus_params_id, hash64, require, unsigned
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


def committed_snapshot(conn, start, identity, cmd, timeout=60):
    """Bind the POSITION at S to the authenticated state committed by S's next child."""
    deadline = time.monotonic() + timeout
    while True:
        current = read_generation(conn)
        require(current[0][3:] == start[0][3:], "import or chain changed before next commitment")
        if current[1] != start[1]:
            break
        require(time.monotonic() < deadline, "no confirming header yet")
        time.sleep(0.25)
    path = chain_read(conn, start[1], 65536, tip=current[1], include_transactions=False)
    witness = hash64(path["addedChainBlockHashes"][0])
    view = json.loads(subprocess.check_output([*cmd, "--commitment-block", witness], timeout=60))
    require(view["selected"] == start[1] and view["committedBy"] == witness and view["explicitHeader"] is True
            and view["paramsId"] == start[3], "wrong committed state")
    header = block_read(conn, witness)["verboseData"]
    require(header["selectedParentHash"] == start[1] and header["isChainBlock"] is True,
            "committing header left the selected chain")
    require(read_generation(conn)[0][3:] == start[0][3:] and identity == conn.call("getInfo")["p2pId"],
            "identity or import changed during commitment")
    return view


def collect(args, pair):
    borsh, wire = pair
    conn = WsRpc("127.0.0.1", wire)
    try:
        identity = conn.call("getInfo")["p2pId"]
        start = read_generation(conn)
        require(start[2:] == (args.genesis, args.params), "unmatched chain")
        cmd = [str(args.cli.resolve(strict=True)), "--network", "devnet-1", "--rpc", f"127.0.0.1:{borsh}"]
        for name in ("paid_devnet_profile", "paid_falcon", "common_role_release_v2", "tb1_generation_rules",
                     "gc2_isolated_profile", "gc2_capacity", "minimal_gc2_activation"):
            if values := getattr(args, name):
                require(all(not s.startswith("-") for s in values), "invalid parameter")
                cmd.extend(["--"+name.replace("_", "-"), *values])
        cmd.extend(["palw", "auction-status"])
        if isinstance(getattr(args, "retained", None), dict):
            return replay_stage(conn, cmd, args, start, identity, pair)
        if isinstance(getattr(args,"stage_model",None),str):
            return collect_stage(conn,cmd,args,start,identity,pair,committed_snapshot)
        multiple = isinstance(args.order, list)
        if multiple:
            cmd.append("--round")
        for key in args.order if multiple else [args.order]:
            cmd.extend(["--order", key])
        if getattr(args, "verify_credit", None) is True:
            return verify_credit(conn, cmd, args.opening, args.closing, start, identity, args.mdc)
        if getattr(args, "verify_payments", None) is True:
            return verify_payments(conn, cmd, args.opening, args.closing, start, identity)
        view = json.loads(subprocess.check_output(cmd, timeout=60))
        # Use the previous state only to discover owner/model pairs.
        require(view["committedBy"] == start[1] and view["explicitHeader"] is False, "CLI selected another tip")
        require(view["paramsId"] == args.params, "CLI profile differs")

        def position_for(model, owner):
            return conn.call("getMoe3Position", dict(parent=start[1], model=hash64(model), owner=hash64(owner),
                                                    spender=owner, bondTxid="", bondIndex=0))

        if multiple:
            orders = view["auction"]["orders"]
            require(set(orders) == set(args.order), "missing or unexpected order")
            position = {}
            stage = "open" if args.capture_open else "closed"
            for item in orders.values():
                require(item["status"] == stage, "unexpected order stage")
                if item["owner"] not in position:
                    model = item["model"] if args.capture_open else item["clearing"]["model"]
                    position[item["owner"]] = position_for(model, item["owner"])
            if not args.capture_open:
                path = chain_read(conn, args.original_parent, 65536, tip=start[1], include_transactions=False)
                require(next(iter(orders.values()))["clearing"]["block"] in path["addedChainBlockHashes"],
                        "clearing outside the selected interval")
        else:
            order = view["auction"]["order"]
            position = position_for(order["clearing"]["model"], order["owner"])
        require(start == read_generation(conn) and identity == conn.call("getInfo")["p2pId"],
                "node, selected state or import changed during observation")
        confirmed = committed_snapshot(conn, start, identity, cmd)
        if multiple:
            require(set(confirmed["auction"]["orders"]) == set(args.order), "committed order set differs")
            for key, row in confirmed["auction"]["orders"].items():
                require(row["status"] == stage and row["owner"] == orders[key]["owner"]
                        and (args.capture_open or row["clearing"] == orders[key]["clearing"]),
                        "order changed during observation")
        else:
            require(confirmed["auction"]["order"] == order, "order changed during observation")
            check(confirmed, position, args.order, args.params)
        return dict(peer=identity, genesis=start[2], stamp=start[0], order=confirmed, position=position, ports=pair)
    finally:
        conn.close()


def compare(rows):
    require(len(rows) == 4 and all(isinstance(r["peer"], str) and r["peer"] for r in rows)
            and len({r["peer"] for r in rows}) == 4, "need four distinct peer IDs")
    staged = any("market" in row for row in rows)
    if staged:
        require(all("market" in row for row in rows), "incomplete stage comparison")
    for name in (("order","position","market","genesis") if staged else ("order", "position")):
        require(len({json.dumps(row[name], sort_keys=True) for row in rows}) == 1,
                "inconsistent "+name)
    scope = "v6 selected stage, named orders and balances" if staged else "one selected order and POSITION only"
    result = {"scope": scope, "observations": rows}
    if staged:
        phase = rows[0]["market"]["auction"]["phase"]
        result.update(genesis=rows[0]["genesis"], stage="continuous" if phase == "continuous" else "listing")
    return result


def retained_stage(image, genesis, params, model, orders):
    rows = image["observations"]
    prior = compare(rows)
    require(prior.get("stage") in ("listing", "continuous") and prior["stage"] == image["stage"]
            and image["genesis"] == prior["genesis"] == genesis, "wrong retained listing or chain")
    saved = rows[0]
    view = saved["order"]
    require(view["paramsId"] == params and view["selected"] != view["committedBy"], "wrong retained profile or header")
    check_stage(model, orders, view, saved["market"], saved["position"])
    return saved


def replay_result(rows, args):
    require(len(rows) == 4 and len({r["peer"] for r in rows if r["peer"]}) == 4
            and len({canonical(r["checkpoint"]) for r in rows}) == 1, "different peers or reconstructed market state")
    return dict(stage="replay", genesis=args.genesis, params=args.params, model=args.stage_model,
                orders=args.order, observations=rows,
                scope="selected header, full parent carriage, named orders, reservations, queue and market. "
                      "No assertion of process restart, live balances or settlement")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--cli", type=Path, required=True)
    p.add_argument("--peer", type=int, action="append", nargs=2, metavar=("BORSH_PORT","JSON_PORT"), required=True)
    p.add_argument("--order", required=True, action="append")
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--stage-model", help="v6 model ID for phase, named orders and reserved assets at one committed parent")
    mode.add_argument("--capture-open", action="store_true", help="capture every open order before the cutoff")
    mode.add_argument("--verify-close", type=Path, help="compare against the retained --capture-open JSON")
    for flag in ("genesis", "params"):
        p.add_argument("--"+flag, required=True)
    for name in ("paid-devnet-profile", "paid-falcon", "common-role-release-v2", "tb1-generation-rules",
                 "gc2-isolated-profile", "gc2-capacity", "minimal-gc2-activation"):
        p.add_argument("--"+name, nargs=3 if name=="paid-devnet-profile" else 2,
                       required=name in ("paid-devnet-profile", "gc2-isolated-profile", "minimal-gc2-activation"))
    mode.add_argument("--verify-payments", type=Path, nargs=2, metavar=("OPEN", "CLOSED"),
                      help="check the selected coinbase outputs and unspent proceeds from a retained pair")
    mode.add_argument("--verify-credit", type=Path, nargs=2, metavar=("OPEN", "CLOSED"),
                      help="audit the first selected burn from an isolated, previously empty credit ledger")
    previous = p.add_mutually_exclusive_group()
    previous.add_argument("--verify-listing", type=Path, help="audit the immediate close of a saved --stage-model auction")
    previous.add_argument("--verify-switch", type=Path, help="audit the first continuous parent against a saved --stage-model round 40")
    previous.add_argument("--replay-stage", type=Path,
                          help="reread a saved v6 --stage-model witness after restart or branch change")
    args = p.parse_args()
    if args.replay_stage:
        require(args.stage_model, "historical replay requires --stage-model")
        args.retained = retained_stage(json.loads(args.replay_stage.read_text()), args.genesis,
                                       args.params, args.stage_model, args.order)
    if args.verify_listing or args.verify_switch:
        require(args.stage_model, "listing replay requires --stage-model")
        args.opening = json.loads((args.verify_listing or args.verify_switch).read_text())
        prior = verify_capture(args.opening, "open", switch=True)
        require(prior["genesis"] == args.genesis and prior["market"]["auction"]["model"] == args.stage_model
                and prior["order"]["paramsId"] == args.params and (not args.verify_switch or prior["market"]["auction"]["settledRounds"] == 39),
                "wrong saved listing")
    require(len(set(map(hash64, args.order))) == len(args.order), "duplicate order ID")
    if args.stage_model:
        hash64(args.stage_model)
    elif args.verify_payments or args.verify_credit:
        files = args.verify_payments or args.verify_credit
        args.opening, args.closing = (json.loads(p.read_text()) for p in files)
        if args.verify_credit:
            args.mdc = trial(args.minimal_gc2_activation, listing=args.opening["stage"] == "listing")
            args.verify_credit = True
        else:
            args.verify_payments = True
        verify_pair(args.opening, args.closing)
        require(set(args.order) == set(args.opening["observations"][0]["order"]["auction"]["orders"]),
                "retained order set differs")
    elif args.verify_close:
        opening = json.loads(args.verify_close.read_text())
        original = verify_capture(opening, "open")["order"]
        require(opening["genesis"] == args.genesis and original["paramsId"] == args.params and
                set(original["auction"]["orders"]) == set(args.order), "opening profile or order set differs")
        args.original_parent = original["selected"]
    elif not args.capture_open:
        require(len(args.order) == 1, "multiple IDs require --capture-open or --verify-close")
        args.order = args.order[0]
    hash64(args.genesis)
    consensus_params_id(args.params)
    ports = {v for pair in args.peer for v in pair}
    require(len(args.peer)==4 and len(ports)==8 and all(0<v<65536 for v in ports), "invalid peer ports")
    with ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(lambda pair: collect(args, pair),args.peer))
    if args.replay_stage:
        result = replay_result(rows, args)
    elif args.verify_credit:
        require(len({r["peer"] for r in rows}) == 4 and len({canonical(r["credit"]) for r in rows}) == 1,
                "inconsistent credit observations")
        result = dict(stage="credit", genesis=args.genesis, observations=rows,
                      scope="first selected market burn, credit boundary and sampled budget totals")
    elif args.verify_payments:
        require(len(set(r["peer"] for r in rows)) == 4 and len({canonical(r["settlement"]) for r in rows}) == 1
                and len({r["observedAt"] for r in rows}) == 1, "inconsistent payment observations")
        result = dict(stage="payments", genesis=args.genesis, observations=rows,
                      scope="buyer refunds and seller proceeds through unspent coinbase outputs")
    elif args.verify_close or args.capture_open:
        result = dict(stage="open" if args.capture_open else "closed", genesis=args.genesis,
                      observations=rows, scope="single-market round, before native payout delivery")
        if args.verify_close:
            result["verified"] = verify_pair(opening, result)
        else:
            verify_capture(result, "open")
    else:
        result = compare(rows)
        if args.verify_switch or args.verify_listing:
            result["verified"] = verify_pair(args.opening, result)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
