"""Read-only settlement audit for the controlled single-market MOE3 drill."""
from collections import Counter, defaultdict
from hashlib import blake2b
import json
import subprocess

from auction_stage import replay_switch
from auction_round import canonical, le, raw, verify_pair
from protected_claim_observation import block_read, chain_read, hash64, require, unsigned
from rfc12_acceptance_observe import rfc12_state_value
from testnet12_tx_observations import read_generation


def queue_key(domain, data):
    digest = blake2b(data, key=b"misaka-palw/state-v2/model-" + domain + b"/v1").hexdigest()
    return "ff" + digest[2:]


def seller_scheme(snapshot):
    # Old standalone books have no scheme field. Unknown or partial
    # evidence must never select a key by trial and error against the queue.
    auction = snapshot["auction"]
    if "sellerPayoutScheme" not in auction:
        return None
    require(auction["sellerPayoutScheme"] == "market-seller-v1", "unknown seller payout scheme")
    return auction["sellerPayoutScheme"]


def obligations(report, orders, daa, scheme=None):
    """One controlled market closes first, before any ordinary moves."""
    require(scheme in (None, "market-seller-v1"), "unknown seller payout scheme")
    expected = {}

    def add(key, owner, amount):
        require(key not in expected and unsigned(amount) > 0, "duplicate or empty payout")
        expected[key] = (hash64(owner), amount)

    for key, row in orders.items():
        if row["buy"] and row["releasedSompi"]:
            add(queue_key(b"refund", raw(key)), row["owner"], row["releasedSompi"])
    for owner, amount in report["sellerProceedsSompi"].items():
        if scheme is None:
            data = raw(report["model"]) + raw(owner) + le(daa) + le(0, 4) + b"moe3-batch-sell"
            key = queue_key(b"payout", data)
        else:
            data = raw(report["model"]) + b"\x00" + raw(report["receipt"]) + raw(owner)
            digest = blake2b(data, key=b"misaka-palw/state-v2/market-seller/v1").hexdigest()
            key = "ff" + digest[2:]
        add(key, owner, amount)
    require(expected, "no seller proceeds or buyer refund in this round")
    return expected


def scheduled(snapshot, expected, consumed):
    rows = snapshot["auction"]["payouts"]
    require(len(rows) <= 1024, "oversized pending payout set")
    keys = [hash64(r["key"]) for r in rows]
    require(keys == sorted(set(keys)), "noncanonical queue")
    require(set(keys).intersection(expected) == set(expected).difference(consumed),
            "missing payout or consumed key reappeared")
    due = []
    for index, row in enumerate(rows):
        require(row["scheduled"] is (index < 8), "payment outside scheduled prefix")
        k = row["key"]
        if k in expected:
            require((hash64(row["owner"]), unsigned(row["sompi"])) == expected[k], "wrong payout terms")
            if row["scheduled"]:
                due.append(k)
    return due


def outputs(coinbase, expected, due):
    # Repeated equal refunds to a single buyer are fungible. Check multiplicity,
    # preserve every distinct outpoint and avoid inventing a key-to-index mapping.
    def leg(k):
        owner, amount = expected[k]
        return ("000076c440" + owner + "88a6", amount)

    tracked = {leg(k) for k in expected}
    actual, points = Counter(), {}
    txid = hash64(coinbase["verboseData"]["transactionId"])
    for index, out in enumerate(coinbase["outputs"]):
        pair = (out["scriptPublicKey"], unsigned(out["value"]))
        if pair in tracked:
            actual[pair] += 1
            points[f"{txid}:{index}"] = dict(isCoinbase=True, amount=pair[1], scriptPublicKey=pair[0])
    require(actual == Counter(leg(k) for k in due), "missing, unexpected or duplicate coinbase output")
    return txid, points


def verify_payments(conn, cmd, opening, closing, start, identity):
    report = verify_pair(opening, closing)
    first, last = (image["observations"][0]["order"] for image in (opening, closing))
    require(identity in {r["peer"] for r in opening["observations"]} and
            start[2:] == (opening["genesis"], first["paramsId"]), "payment profile or peer differs")
    orders = last["auction"]["orders"]
    block = next(iter(orders.values()))["clearing"]["block"]
    path = chain_read(conn, first["selected"], 65536, tip=start[1], include_transactions=False)
    history = path["addedChainBlockHashes"]
    require(history and history[0] == first["committedBy"] and block in history and
            last["selected"] in history and history.index(block) <= history.index(last["selected"])
            and history[history.index(last["selected"]) + 1:][:1] == [last["committedBy"]],
            "auction observation left the selected chain")
    replay_switch(cmd, opening, closing)
    # Bound historical body reads independently of the auction interval.
    path = chain_read(conn, block, 4096, tip=start[1])
    children = path["addedChainBlockHashes"]
    require(children == history[history.index(block) + 1:], "selected payment interval changed")
    acceptance = defaultdict(list)
    for row in path["acceptedTransactionIds"]:
        for txid in row["acceptedTransactionIds"]:
            acceptance[txid].append(row["acceptingBlockHash"])
    close_daa = unsigned(block_read(conn, block)["header"]["daaScore"])
    if opening["stage"] == "listing":
        require(last["daa"] == close_daa, "wrong switch DAA")
    scheme = seller_scheme(last)
    require(seller_scheme(first) == scheme, "seller payout scheme changed across clearing")
    expected = obligations(report, orders, close_daa, scheme)
    parent, paid, points, batches = block, set(), {}, []
    listing = opening["stage"] == "listing"
    consumed_root = None
    # For the isolated listing replay also check every subsequent accepted
    # coinbase through the pinned interval, including empty queue prefixes.
    for pay, accepting in zip(children, children[1:]):
        snapshot = json.loads(subprocess.check_output([*cmd, "--commitment-block", pay], timeout=60))
        require(snapshot["selected"] == parent and snapshot["committedBy"] == pay
                and snapshot["explicitHeader"] is True and snapshot["paramsId"] == start[3]
                and seller_scheme(snapshot) == scheme and canonical(snapshot["auction"]["orders"]) == canonical(orders), "wrong payout state")
        due = scheduled(snapshot, expected, paid)
        if len(paid) == len(expected) and consumed_root is None:
            consumed_root = hash64(snapshot["root"])
        body = block_read(conn, pay, transactions=True)
        require(body["verboseData"]["selectedParentHash"] == parent, "payment parent differs")
        txid, created = outputs(body["transactions"][0], expected, due)
        require(acceptance[txid] == [accepting], "missing or duplicate coinbase acceptance")
        witness = block_read(conn, accepting)
        require(witness["verboseData"]["selectedParentHash"] == pay, "acceptance parent differs")
        for key, entry in created.items():
            require(key not in points, "repeated payout outpoint")
            points[key] = dict(entry, blockDaaScore=unsigned(witness["header"]["daaScore"]))
        batches.append(dict(parent=parent, root=hash64(snapshot["root"]), paid=pay,
                            accepted=accepting, due=due, outpoints=sorted(created)))
        paid.update(due)
        parent = pay
        if len(paid) == len(expected) and (not listing or accepting == children[-1]):
            after = json.loads(subprocess.check_output([*cmd, "--commitment-block", accepting], timeout=60))
            require(after["selected"] == pay and after["committedBy"] == accepting
                    and after["explicitHeader"] is True and after["paramsId"] == start[3]
                    and seller_scheme(after) == scheme and canonical(after["auction"]["orders"]) == canonical(orders)
                    and not scheduled(after, expected, paid), "wrong post-payment commitment")
            if consumed_root is None:
                consumed_root = hash64(after["root"])
            break
    require(paid == set(expected) and len(points) == len(expected), "await selected payment and acceptance")
    # Use one stable, current sink for op 246 after the historical reads.
    current = read_generation(conn)
    require(current[0][3:] == start[0][3:], "import changed during payout replay")
    if current[1] != start[1]:
        chain_read(conn, start[1], 4096, tip=current[1], include_transactions=False)
    keys = sorted(points)
    for i in range(0, len(keys), 64):
        chunk = keys[i:i+64]
        result = rfc12_state_value(conn, chunk)
        require(result["virtualSelectedParent"] == current[1]
                and canonical(result["pointStates"]) == canonical({k: points[k] for k in chunk}),
                "unspent payout, amount, owner or accepting DAA differs")
    require(read_generation(conn) == current and conn.call("getInfo")["p2pId"] == identity,
            "changed peer or state during payout confirmation")
    return dict(peer=identity, observedAt=current[1], settlement=dict(receipt=report["receipt"],
                queue=expected, batches=batches, consumedRoot=consumed_root, utxos=points))
