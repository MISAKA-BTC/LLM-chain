"""Read direct PXA2 heads only. A decoded wire kind is never a grant.

palw_exec_v2_anchor.rs walks additional parents and skips old, stale or
foreign heads. Its count and root describe that closure, not the head list.
Check selected-branch budget consumption separately for actual admissions.
"""
from hashlib import blake2b
from struct import pack, unpack_from

from protected_claim_observation import block_read, hash64, require


ANCHOR_FIXED = 1 + 1 + 4 + 64  # version, number of heads, closure count, root


def _heads(payload, direct_only=False):
    require(isinstance(payload, str), 'missing coinbase payload')
    raw = bytes.fromhex(payload)
    require(len(raw) == len(payload) // 2 and len(payload) % 2 == 0, 'invalid payload hex')
    if not raw.endswith(b'PXA2'):
        return []
    require(len(raw) >= 6, 'short PXA2 trailer')
    size = int.from_bytes(raw[-6:-4], 'little')
    body = raw[-6-size:-6]
    require(len(body) == size and size >= ANCHOR_FIXED and body[0] == 1, 'invalid PXA2 body')
    n = body[1]
    require(1 <= n <= 8 and size == ANCHOR_FIXED + 64*n, 'invalid PXA2 head count')
    heads = [hash64(body[i:i+64].hex()) for i in range(2, 2+64*n, 64)]
    require(heads == sorted(set(heads)), 'noncanonical PXA2 heads')
    if direct_only:
        require(unpack_from('<I', body, 2 + 64*n)[0] == n, 'closure requires an independent replay')
    return heads


def _anchor_root(members):
    # palw_exec_v2_anchor.rs::palw_exec_v2_root sorts by typed coordinates
    # and then hash. An odd leaf is promoted unchanged.
    def digest(label, data):
        return blake2b(data, key=b'misaka-palw/exec-v2/anchor/' + label + b'/v1').digest()

    level = [digest(b'leaf', block + packed) for _, block, packed in sorted(members)]
    while len(level) > 1:
        level = [digest(b'node', level[i] + level[i+1]) if i+1 < len(level) else level[i]
                 for i in range(0, len(level), 2)]
    return digest(b'root', pack('<Q', len(members)) + level[0])


def network_domain(network, genesis):
    """palw_network_domain_v2_for uses the displayed NetworkId and raw genesis."""
    require(isinstance(network, str) and network, 'missing network ID')
    name = network.encode()
    return blake2b(pack('<Q', len(name)) + name + bytes.fromhex(hash64(genesis)),
                   key=b'misaka-palw/attempt-v2/network-domain/v1').digest()


def _decode(block, domain):
    # Fixed Borsh fields in palw_exec_v2.rs, including both Option tags.
    header = block['header']
    data = header['palwCommitment']
    require(type(header['powAlgoId']) is int and header['powAlgoId'] == 10 and isinstance(data, list) and len(data) <= 16384
            and all(type(b) is int for b in data), 'invalid lane')
    raw = bytes(data)
    require(raw[:5] == b'PXE2\x02' and raw[69:133].hex() == hash64(block['verboseData']['selectedParentHash']),
            'invalid PXE2 anchor')
    require(domain is None or raw[5:69] == domain, 'foreign PXE2 network')
    if raw[133:135] == b'\x01\x01':
        root = 146
        require(len(raw) >= root and raw[145] == 0, 'ambiguous TX')
        rnd, permit = unpack_from('<QH', raw, 135)
        require(permit < 10 and raw[root:root+64].hex() == hash64(header['hashMerkleRoot']), 'invalid TX')
        result = ('execTx', rnd, permit)
    else:
        require(raw[133:136] == b'\x02\x00\x01', 'invalid slice tags')
        # Ten roots, two u32s, a u64 pair and a 68-byte bond.
        root = 136 + 10*64 + 8 + 16 + 68
        work = raw[136:root]
        require(len(work) == root-136 and work[-68:] == raw[root+64:root+132], 'invalid slice bond')
        # PalwWorkSliceV1::validate_shape, offsets relative to root_claim_id.
        start, end = unpack_from('<QQ', work, 264)
        require(unpack_from('<I', work, 64)[0] < 128 and start < end
                and all(any(work[i:i+64]) for i in (0, 68, 132, 200, *range(280, 664, 64))),
                'invalid slice shape')
        identity = blake2b(work, key=b'misaka-palw/exec-v2/slice/id/v1').digest()
        payload = blake2b(identity + work[-196:-68], key=b'misaka-palw/exec-v2/slice/payload/v1').digest()
        require(raw[root:root+64] == payload, 'invalid slice payload')
        result = ('slice', None, None)
    key = root + 64 + 68
    sig = key + 4 + 2592
    require(len(raw) == sig+4+4627 and unpack_from('<I', raw, key)[0] == 2592
            and unpack_from('<I', raw, sig)[0] == 4627, 'invalid PXE2 lengths')
    return result


def read_carriers(rpc, accepting_block: str, *, direct_only=False) -> list[dict]:
    """Return direct wire types. Malformed trailers and RPC failures propagate."""
    return block_carriers(rpc, block_read(rpc, accepting_block, transactions=True), direct_only=direct_only)


def block_carriers(rpc, block, *, direct_only, domain=None):
    """Decode a previously identity-checked accepting block and its direct heads."""
    require(block.get('transactions'), 'missing coinbase')
    rows, members = [], []
    payload = block['transactions'][0]['payload']
    heads = _heads(payload, direct_only)
    require(not heads or block['header']['powAlgoId'] != 10, 'lane block cannot anchor EXEC')
    for head in heads:
        carrier = block_read(rpc, head)
        try:
            kind, rnd, permit = _decode(carrier, domain)
        except (KeyError, TypeError, ValueError):
            kind, rnd, permit = 'unknown', None, None
        if direct_only:
            require(kind != 'unknown', 'unknown EXEC member')
            if kind == 'execTx':
                coords = (1, rnd, permit)
                packed = pack('<BQH', *coords)
            else:
                body = bytes(carrier['header']['palwCommitment'])
                coords = (2, body[136:200], unpack_from('<I', body, 200)[0])
                packed = pack('<B64sI', *coords)
            members.append((coords, bytes.fromhex(head), packed))
        rows.append(dict(block=head, kind=kind, round=rnd, permitIndex=permit))
    if members:
        require(_anchor_root(members) == bytes.fromhex(payload)[-70:-6], 'EXEC coverage root mismatch')
    return rows
