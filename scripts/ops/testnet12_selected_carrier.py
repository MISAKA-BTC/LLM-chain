"""Read-only T12 selected receipt for a single signed carrier, including merged sources.

Use authenticated RPC peers and check the same selected point and node generation
around this read. Recompute the body and accepted-ID roots from the RPC data.
"""
from hashlib import blake2b
from types import MappingProxyType

import smol_admission_carriers as c
from testnet12_public_fence_preflight import digest64, require, uint

ACCEPTED = b"AcceptedIdMerkleBranchHash64"
BODY = b"MerkleBranchHash64"


def number(n, size=8):
    require(uint(n) and n < 1 << (8*size), "invalid transaction number")
    return n.to_bytes(size, "little")


def raw(value, size=None):
    data = bytes.fromhex(value)
    require(data.hex() == value and (size is None or len(data) == size), "wrong transaction encoding")
    return data


def vector(data):
    return number(len(data))+data


def transaction_hash(tx, *, identifier=False):
    """Same field order as consensus/core/src/hashing/tx.rs. ID omits ordinary signatures and mass."""
    network = raw(tx["subnetworkId"], 20)
    full = not identifier or network == b"\x01"+bytes(19)
    h = blake2b(key=b"TransactionID64" if identifier else b"TransactionHash64")
    h.update(number(tx["version"], 2)+number(len(tx["inputs"])))
    for entry in tx["inputs"]:
        point = entry["previousOutpoint"]
        h.update(raw(point["transactionId"], 64)+number(point["index"], 4))
        if full:
            h.update(vector(raw(entry["signatureScript"]))+number(entry["sigOpCount"], 1))
        else:
            h.update(number(0))
        h.update(number(entry["sequence"]))
    h.update(number(len(tx["outputs"])))
    for output in tx["outputs"]:
        script = raw(output["scriptPublicKey"])
        require(len(script) >= 2, "missing script version")
        h.update(number(output["value"])+script[:2][::-1]+vector(script[2:]))
    h.update(number(tx["lockTime"])+network+number(tx["gas"])+vector(raw(tx["payload"])))
    mass = number(tx["mass"])
    if full and tx["mass"]:
        h.update(mass)
    return h.hexdigest()


def root(leaves, key):
    layer = list(leaves)
    require(layer and key in (ACCEPTED, BODY), "empty or unknown receipt tree")
    while len(layer) > 1:
        if len(layer) % 2:
            layer.append(bytes(64))
        layer = [blake2b(layer[i]+layer[i+1], key=key).digest() for i in range(0, len(layer), 2)]
    return layer[0]


def chained(parent_root, ids):
    require(len(set(ids)) == len(ids), "duplicate accepted ID")
    batch = root(sorted(raw(i, 64) for i in ids), ACCEPTED)
    return blake2b(raw(parent_root, 64)+batch, key=ACCEPTED).hexdigest()


def selected_group(peer, start, sink, txid):
    """Scan every page to the pinned sink, even after finding a match."""
    require(all(digest64(h) for h in (start, sink, txid)), "invalid carrier pins")
    origin = c.block(peer, start)
    require(origin["header"]["hash"] == start and origin["verboseData"]["isChainBlock"] is True,
            "carrier origin left the selected chain")
    commitment = origin["header"]["acceptedIdMerkleRoot"]
    cursor, seen, match = start, {start}, None
    for _ in range(64):
        if cursor == sink:
            return match
        page = peer.call("getVirtualChainFromBlock", dict(startHash=cursor, includeAcceptedTransactionIds=True,
                                                           minConfirmationCount=None))
        blocks, groups = page["addedChainBlockHashes"], page["acceptedTransactionIds"]
        require(page["removedChainBlockHashes"] == [] and blocks and len(blocks) == len(groups),
                "reorg or incomplete carrier page")
        first = c.block(peer, blocks[0])
        require(first["header"]["hash"] == blocks[0] and first["verboseData"]["isChainBlock"] is True
                and first["verboseData"]["selectedParentHash"] == cursor, "wrong selected page boundary")
        for block, group in zip(blocks, groups, strict=True):
            require(cursor != sink and digest64(block) and block not in seen and group["acceptingBlockHash"] == block,
                    "changed sink or invalid carrier page")
            ids = group["acceptedTransactionIds"]
            require(isinstance(ids, list), "missing selected acceptance list")
            # A missing match is meaningful only if all accepted IDs through
            # the pinned sink are accounted for, including pages after a hit.
            commitment = chained(commitment, ids)
            if txid in ids:
                require(match is None and ids.count(txid) == 1, "duplicate selected carrier acceptance")
                match = (cursor, block, ids)
            seen.add(block)
            cursor = block
        last = first if len(blocks) == 1 else c.block(peer, cursor)
        require(last["header"]["hash"] == cursor and last["verboseData"]["isChainBlock"] is True
                and (len(blocks) == 1 or last["verboseData"]["selectedParentHash"] == blocks[-2])
                and last["header"]["acceptedIdMerkleRoot"] == commitment, "wrong carrier page commitment")
    require(cursor == sink, "carrier path exceeds page budget")
    return match


def _verified_body(body, source):
    require(body["header"]["hash"] == source, "wrong carrier source")
    leaves, signed = [], {}
    for tx in body["transactions"]:
        identity, digest = transaction_hash(tx, identifier=True), transaction_hash(tx)
        meta = tx["verboseData"]
        require((meta["transactionId"], meta["hash"], meta["blockHash"]) == (identity, digest, source),
                "different transaction ID, signature hash or block")
        leaves.append(bytes.fromhex(digest))
        # Ambiguity is a property of the requested ID, even for identical signatures.
        signed[identity] = None if identity in signed else digest
    require(root(leaves, BODY).hex() == body["header"]["hashMerkleRoot"], "wrong carrier body root")
    return MappingProxyType(signed)


def _matches(signed, txid, signed_hash):
    if txid not in signed:
        return False
    require(signed[txid] is not None and signed[txid] == signed_hash, "ambiguous or different signed carrier")
    return True


def verify_body(body, source, txid, signed_hash):
    return _matches(_verified_body(body, source), txid, signed_hash)


def receipt(peer, start, sink, txid, signed_hash):
    return _receipt(peer, start, sink, txid, signed_hash, {})


def batch_receipts(peer, start, sink, requested):
    """One peer, one selected read. Never share bodies across calls or cache tip checks."""
    items = tuple(requested.items())
    if len(items) == 1:
        txid, digest = items[0]
        return {txid: receipt(peer, start, sink, txid, digest)}
    sources = {}
    return {txid: _receipt(peer, start, sink, txid, digest, sources)
            for txid, digest in items}


def _receipt(peer, start, sink, txid, signed_hash, sources):
    require(digest64(signed_hash), "missing signed carrier hash")
    group = selected_group(peer, start, sink, txid)
    if group is None:
        require(peer.call("getBlockDagInfo")["sink"] == sink, "changed carrier sink")
        return None
    parent, accepting, ids = group
    body = c.block(peer, accepting)
    v, head = body["verboseData"], body["header"]
    require(v["selectedParentHash"] == parent and v["isChainBlock"] is True and head["hash"] == accepting
            and uint(head["daaScore"]), "wrong carrier accepting block")
    matches = []
    for source in sorted({parent, *v["mergeSetBluesHashes"], *v["mergeSetRedsHashes"]}):
        require(digest64(source), "invalid carrier source")
        if source not in sources:
            source_body = c.block(peer, source, True)
            index = _verified_body(source_body, source)
            sources[source] = (index, source_body["verboseData"].get("isChainBlock"),
                               source_body["header"].get("acceptedIdMerkleRoot"))
        index, on_chain, prior = sources[source]
        if source == parent:
            require(on_chain is True and chained(prior, ids) == head["acceptedIdMerkleRoot"],
                    "wrong committed acceptance root")
        if _matches(index, txid, signed_hash):
            matches.append(source)
    require(matches and peer.call("getBlockDagInfo")["sink"] == sink, "missing signed source or changed carrier sink")
    return dict(acceptingBlock=accepting, acceptingDaa=head["daaScore"], parent=parent, sources=matches,
                acceptedRoot=head["acceptedIdMerkleRoot"], acceptedCount=len(ids), transactionId=txid,
                signedHash=signed_hash)
