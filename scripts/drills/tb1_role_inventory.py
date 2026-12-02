"""Read all collateral-backed ROLE lease IDs for a duty window at one testnet-12 tip."""
import argparse
import json

from tb1_recovery_request import digest


def inventory(rpc, start, end):
    dag = rpc.call("getBlockDagInfo")
    if dag["network"] != "testnet-12":
        raise ValueError("expected testnet-12")
    tip = dag["sink"]
    digest(tip, 64)
    header = rpc.call("getBlock", {"hash": tip, "includeTransactions": False})["block"]["header"]
    daa = int(header["daaScore"])
    if header["hash"] != tip or not daa <= start < end < 2**64:
        raise ValueError("invalid duty window or selected header")
    ids = []
    after = None
    while True:
        key = f"{tip}/{start}/{end}" + (f"/{after}" if after else "")
        reply = rpc.call("getPalwFenceSchedule", {"view": "tb1-role-lease-page", "key": key})
        if not reply.get("available") or not reply.get("found") or int(reply["nowDaa"]) != daa:
            raise ValueError("ROLE inventory unavailable at selected DAA")
        row = json.loads(reply["viewJson"])
        if (row["point"], row["dutyFromDaa"], row["dutyUntilExclusiveDaa"]) != (tip, start, end):
            raise ValueError("ROLE page differs from selected tip or duty window")
        page, cursor = row["fundedLeaseIds"], row["nextAfter"]
        if not isinstance(page, list) or len(page) > 32:
            raise ValueError("invalid ROLE inventory page")
        previous = after
        for lease in page:
            digest(lease, 64)
            if previous is not None and lease <= previous:
                raise ValueError("unordered ROLE inventory")
            previous = lease
        ids.extend(page)
        if cursor is None:
            break
        digest(cursor, 64)
        if (after is not None and cursor <= after) or (page and cursor < page[-1]):
            raise ValueError("invalid ROLE inventory continuation")
        after = cursor
    if rpc.call("getBlockDagInfo")["sink"] != tip:
        raise ValueError("selected tip changed during ROLE inventory")
    return {"point": tip, "daa": daa, "dutyFromDaa": start, "dutyUntilExclusiveDaa": end, "fundedLeaseIds": ids}


if __name__ == "__main__":
    from misaka_wrpc_json import WsRpc

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("duty_from", type=int)
    parser.add_argument("duty_until", type=int)
    args = parser.parse_args()
    rpc = WsRpc(port=args.port, timeout=10)
    try:
        print(json.dumps(inventory(rpc, args.duty_from, args.duty_until)))
    finally:
        rpc.close()
