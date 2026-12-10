"""Read native authenticated selected-chain pages against a fixed sink."""
import ast
import time

METHOD = "getVirtualChainFromBlock"
CONTINUATIONS = {
    "GC2 virtual chain: GC2 authenticated history continues in the next bounded slice",
    "GC2 virtual chain changed during the read",
}


def continuation(error):
    prefix = METHOD + ": "
    if type(error) is not RuntimeError or not str(error).startswith(prefix):
        return False
    try:
        details = ast.literal_eval(str(error)[len(prefix):])
    except (SyntaxError, ValueError):
        return False
    return (type(details) is dict and set(details) == {"code", "message", "data"}
            and type(details["code"]) is int and details["code"] == 0
            and details["data"] is None and type(details["message"]) is str
            and details["message"] in CONTINUATIONS)


def selected_history(call, start, sink, *, max_calls=256, max_seconds=120, delay=0.1):
    def check_sink():
        if call("getBlockDagInfo")["sink"] != sink:
            raise RuntimeError("selected sink changed during authenticated history read")

    cursor = start
    seen = {start}
    added, groups = [], []
    deadline = time.monotonic() + max_seconds
    check_sink()
    for _ in range(max_calls):
        if time.monotonic() >= deadline:
            break
        try:
            page = call(METHOD, {"startHash": cursor, "includeAcceptedTransactionIds": True})
        except RuntimeError as error:
            if not continuation(error):
                raise
            check_sink()
            time.sleep(delay)
            continue
        check_sink()
        blocks = page["addedChainBlockHashes"]
        rows = page["acceptedTransactionIds"]
        if (page["removedChainBlockHashes"] != [] or type(blocks) is not list or type(rows) is not list
                or [row["acceptingBlockHash"] for row in rows] != blocks):
            raise RuntimeError("native selected history removed blocks or supplied incomplete acceptance rows")
        if (len(set(blocks)) != len(blocks) or seen.intersection(blocks)
                or any(type(row["acceptedTransactionIds"]) is not list
                       or len(set(row["acceptedTransactionIds"])) != len(row["acceptedTransactionIds"])
                       for row in rows)):
            raise RuntimeError("native selected history repeated a block or transaction in a row")
        if (sink in blocks and blocks[-1] != sink) or (not blocks and cursor != sink):
            raise RuntimeError("native selected history passed or failed to reach the pinned sink")
        seen.update(blocks)
        added.extend(blocks)
        groups.extend(rows)
        cursor = blocks[-1] if blocks else cursor
        if cursor == sink:
            return {"addedChainBlockHashes": added, "removedChainBlockHashes": [],
                    "acceptedTransactionIds": groups}
    raise RuntimeError("native selected history did not finish within its read budget")
