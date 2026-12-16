"""Synthetic committed rows only. No node or network required."""
from hashlib import blake2b
from pathlib import Path
from struct import pack
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from testnet12_bmr1_observe import SavedReplies, inspect_rows, snapshot


OWNER, MODEL, TX = b"O" * 64, b"M" * 64, b"T" * 64
BOND, KEY = TX + pack("<I", 2570), TX + pack(">I", 2570)
SOURCE = b"F" + KEY
PANEL = b"K\x02" + MODEL + KEY
FIRST, SECOND = (b"L" + KEY + pack(">Q", i) for i in (1, 2))
ESCROW = b"c" + SECOND[1:]


def rows():
    return {
        SOURCE: BOND + OWNER + pack("<QQ", 50, 2),
        FIRST: BOND + OWNER + pack("<Q", 1) + MODEL + pack("<BQB?Q", 2, 30, 0, True, 5),
        SECOND: BOND + OWNER + pack("<Q", 2) + MODEL + pack("<BQBQ?Q", 1, 20, 1, 123, True, 0),
        PANEL: BOND + pack("<Q", 1),
        ESCROW: MODEL,
        b"F" + MODEL: b"unrelated court receipt",
    }


def opening(data):
    # Synthetic version-22 preimage with both collection commitments.
    aux = blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    aux.update(pack("<Q", len(data)))
    items = []
    for name, raw in sorted(data.items()):
        key = pack("<BI", 212, len(name)) + name
        aux.update(key + pack("<I", len(raw)) + raw)
        items.append(dict(key=key.hex(), value=raw.hex()))
    # Post-slash net collateral below nominal reservations is allowed.
    value = pack("<I", 1) + b"P" + OWNER + pack("<QQBQ", 20, 80, 0, 5) + MODEL + bytes(4)
    bonds = blake2b(key=b"misaka-palw/state-v2/collection/v1")
    bonds.update(pack("<Q", 5) + b"bonds" + pack("<Q", 1))
    for raw in (BOND, value):
        bonds.update(pack("<Q", len(raw)) + raw)
    pre = pack("<H", 22) + bonds.digest() + bytes(6 * 64 + 1 + 4 * 64)
    pre += b"kernel-route/v1" + bytes(64) + aux.digest()
    root = blake2b(pre, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
    block = "a" * 128
    cp = dict(block=block, parent="b" * 128, parentStateRoot=root, palwCommitment=root)
    common = dict(available=True, blockHash=block, header=dict(hash=block, palwStateRoot=root), statePreimage=pre.hex())
    return cp, SavedReplies(dict(common, collection="kernel-aux-v32", rows=items),
                            dict(common, collection="bonds", rows=[dict(key=BOND.hex(), value=value.hex())]))


class Observe(unittest.TestCase):
    def test_selected_parent_and_unobserved(self):
        cp, rpc = opening(rows())
        report = snapshot(rpc, cp)
        self.assertEqual((report["status"], report["lots"], report["reservedSompi"]), ("rows-checked", 2, 50))
        self.assertEqual((report["dutyPointers"], report["escrowOwners"], report["sourcesWithoutCurrentBond"]), (1, 1, 0))
        self.assertEqual(inspect_rows(rows(), {})["sourcesWithoutCurrentBond"], 1)
        cp, rpc = opening({b"F" + MODEL: b"unrelated"})
        self.assertEqual(snapshot(rpc, cp)["status"], "not-observed")

    def test_unavailable_changed_or_incomplete_openings(self):
        for collection in ("kernel-aux-v32", "bonds"):
            for change in (dict(available=False), dict(blockHash="c" * 128), dict(rows=[])):
                cp, rpc = opening(rows())
                rpc.replies[collection].update(change)
                with self.subTest(collection=collection, change=change), self.assertRaises(ValueError):
                    snapshot(rpc, cp)

    def test_collision_in_each_namespace_including_gaps(self):
        future = pack(">Q", 7)
        for key, raw in [(b"L" + KEY + future, BOND + OWNER + future[::-1] + rows()[FIRST][140:]),
                         (b"c" + KEY + future, MODEL),
                         (b"K\x0c" + MODEL + KEY, BOND + future[::-1])]:
            with self.subTest(tag=key[:1]), self.assertRaisesRegex(ValueError, "collides"):
                inspect_rows({**rows(), key: raw}, {})

    def test_missing_duplicate_malformed_or_wrong_identity(self):
        data = rows()
        for key, raw in [(SOURCE, None), (SOURCE, data[SOURCE][:-1]), (SOURCE, BOND + OWNER + pack("<QQ", 51, 2)),
                         (SOURCE, BOND + OWNER + pack("<QQ", 50, 2**64 - 1)), (FIRST, None),
                         (FIRST, BOND + MODEL + data[FIRST][132:]), (SECOND, data[SECOND] + b"0"),
                         (PANEL, KEY + pack("<Q", 1)), (PANEL, BOND + pack("<Q", 0)),
                         (b"K\x0b" + MODEL + KEY, data[PANEL]), (ESCROW, b"")]:
            changed = data.copy()
            if raw is None:
                del changed[key]
            else:
                changed[key] = raw
            with self.subTest(tag=key[:1]), self.assertRaises(ValueError):
                inspect_rows(changed, {})
        with self.assertRaisesRegex(ValueError, "operator"):
            inspect_rows(data, {BOND: MODEL})


if __name__ == "__main__":
    unittest.main()
