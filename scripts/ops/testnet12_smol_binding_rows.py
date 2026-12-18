"""Resolve equal-DAA T12 Smol binding receipts using two committed F8 tables."""
from hashlib import blake2b, sha256
from io import BytesIO
import struct

from palw_devnet_spent import pinned_carriage
from testnet12_public_fence_preflight import require


def rows(data, expected):
    # The public F8 layout has a stable leading rendering key. Do not infer
    # membership from byte search. Authenticate every row against the state root.
    prefix = bytes.fromhex("0000332af4")
    require(data.count(prefix) >= 1, "missing staged court prefix")
    index = data.find(prefix)
    offsets = []
    while index != -1:
        if index >= 5 and data[index-5] == 0xf8:
            offsets.append(index)
            require(len(offsets) == 1, "ambiguous staged court prefix")
        index = data.find(prefix, index+1)
    require(len(offsets) == 1, "missing T12 staged court table")
    pos = offsets[0]
    count, = struct.unpack_from("<I", data, pos-4)
    require(0 < count <= (len(data)-pos)//212, "invalid staged court count")
    digest = blake2b(key=b"misaka-palw/state-v2/collection/v1")
    label = b"staged_public_courts"
    digest.update(struct.pack("<Q", len(label))+label+struct.pack("<Q", count))
    entries = {}
    previous = b""
    for _ in range(count):
        key = data[pos:pos+65]
        require(len(key) == 65 and previous < key, "invalid staged key order")
        previous = key
        if key[0] == 0:
            require(pos+283 <= len(data), "truncated rendering contract")
            seats, = struct.unpack_from("<I", data, pos+278)
            end = pos+283+68*seats
            require(seats <= 2 and end <= len(data) and data[pos+65] == data[end-1] == 0,
                    "unexpected rendering contract")
        else:
            end = pos+212
            require(key[0] == 11 and end <= len(data) and data[pos+65] == 17,
                    "unsupported staged court record")
        value = data[pos+65:end]
        for part in (key, value):
            digest.update(struct.pack("<Q", len(part))+part)
        entries[key] = value
        pos = end
    require(digest.hexdigest() == expected, "staged court rows do not match the committed root")
    return entries


def check_change(before, after, opening, daa):
    from smol_admission_carriers import BINDING_SHA256, CLASS, CONTAINER, INVENTORY
    # Offsets apply only to the exact 14,740-byte reviewed opening. First
    # section is the TIR weights inventory. The row retains no program copy.
    require(sha256(opening).hexdigest() == BINDING_SHA256 and opening[14129:14193].hex() == INVENTORY,
            "wrong registered opening")
    key = bytes([11])+bytes.fromhex(CLASS)
    value = (bytes([17])+bytes.fromhex(CONTAINER)+opening[132:196]
             +bytes(2)+opening[14193:14201]+struct.pack("<Q", daa))
    require(key not in before and after == {**before, key: value},
            "expected only the reviewed Smol container row to be inserted")


def verify(rpc, accepted, child, before, after, payload):
    tables = []
    for block, proof in ((accepted, before), (child, after)):
        header = block["header"]
        stream = BytesIO()
        page = pinned_carriage(rpc, header["hash"], stream)
        require(page["root"] == header["palwStateRoot"] and page["parent"] == block["verboseData"]["selectedParentHash"],
                "binding carriage does not open the expected parent")
        tables.append(rows(stream.getvalue(), proof["stagedCourts"]))
    check_change(*tables, payload[3:14743], accepted["header"]["daaScore"])
