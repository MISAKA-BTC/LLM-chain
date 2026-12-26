"""Project the registrant address index on its own VPS before authenticated transport.

Only rows for the exact requested outpoints leave the host. The controller
checks them against a separate virtual UTXO read. Mempool, bond, producer
locks and fee ancestry remain with the original caller. No index caching.
"""
from palw_fleet_pin import identity
from smol_admission_carriers import ADDRESS, SCRIPT, TESTNET12_GENESIS, point, require, synced_dag_info
from testnet12_mad2_first_preflight import document
from testnet12_mad2_funding import uint
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import digest64


def check_boundary(rpc, request, *, node=None):
    if node is None:
        node = identity(rpc)
    dag = synced_dag_info(rpc)
    require(node["genesis"] == TESTNET12_GENESIS and canonical(node) == canonical(request["node"])
            and dag["network"] == "testnet-12" and dag["sink"] == request["sink"]
            and uint(dag["virtualDaaScore"]) and dag["virtualDaaScore"] == request["virtual"],
            "changed fee index peer, import or clock")


def project(rpc, raw):
    """Host side. Use the local authenticated node only, never a caller-selected endpoint."""
    request = document(raw)
    keys = request["outpoints"]
    require(raw == canonical(request) and set(request) == {"node", "sink", "virtual", "outpoints"}
            and digest64(request["sink"]) and uint(request["virtual"]) and isinstance(keys, list)
            and 0 < len(keys) <= 64 and keys == sorted(set(keys)), "invalid index projection")
    for key in keys:
        txid, index = key.split(":")
        require(len(index) <= 10 and key == point(dict(transactionId=txid, index=int(index))), "invalid index key")
    check_boundary(rpc, request)
    rows = rpc.call("getUtxosByAddresses", {"addresses": [ADDRESS]})["entries"]
    entries = {}
    for row in rows:
        key = point(row["outpoint"])
        if key in keys:
            require(key not in entries, "duplicate fee UTXO in address index")
            entries[key] = row
    require(not set(keys).difference(entries), "missing fee UTXO in address index")
    check_boundary(rpc, request)
    return canonical(dict(request=request, entries=[entries[k] for k in keys]))


def read(peer, expected, sink, virtual):
    """Controller side. The transport supplies exactly one fresh project() result."""
    keys = sorted(expected)
    request = dict(node=identity(peer), sink=sink, virtual=virtual, outpoints=keys)
    check_boundary(peer, request, node=request["node"])
    raw = peer.fetch(canonical(request))
    require(isinstance(raw, bytes) and len(raw) <= 128 << 10, "invalid projected index size")
    reply = document(raw)
    require(raw == canonical(reply) and set(reply) == {"request", "entries"}
            and canonical(reply["request"]) == canonical(request) and isinstance(reply["entries"], list)
            and [point(r["outpoint"]) for r in reply["entries"]] == keys, "different index request or result")
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=keys))
    require(coins["available"] is True and coins["reserveBalances"] == [] and coins["sink"] == sink
            and uint(coins["virtualDaa"]) and coins["virtualDaa"] == virtual
            and [r["outpoint"] for r in coins["outpoints"]] == keys, "different virtual fee point")
    for row, coin in zip(reply["entries"], coins["outpoints"], strict=True):
        entry = row["utxoEntry"]
        require(coin["present"] is True and uint(coin["amount"]) and uint(entry["amount"])
                and entry["amount"] == coin["amount"] and uint(coin["scriptVersion"], 16)
                and format(coin["scriptVersion"], "04x") + coin["scriptHex"] == entry["scriptPublicKey"] == SCRIPT
                and uint(coin["blockDaaScore"]) and uint(entry["blockDaaScore"])
                and coin["blockDaaScore"] == entry["blockDaaScore"] and type(coin["isCoinbase"]) is bool
                and coin["isCoinbase"] is entry["isCoinbase"], "index differs from virtual fee UTXO")
    check_boundary(peer, request)
    return reply["entries"]
