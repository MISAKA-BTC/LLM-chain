import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from tb1_role_inventory import inventory


def ident(i):
    return i.to_bytes(64, "big").hex()


class InventoryRpc:
    def __init__(self, fault=None):
        self.fault = fault
        self.page = 0

    def call(self, method, args=None):
        tip = ident(90)
        if method == "getBlockDagInfo":
            return {"network": "testnet-12", "sink": ident(91) if self.page and self.fault == "reorg" else tip}
        if method == "getBlock":
            return {"block": {"header": {"hash": tip, "daaScore": 10}}}
        ids, cursor = [([ident(1)], ident(2)), ([], ident(3)), ([ident(4)], None)][self.page]
        suffix = ["", "/" + ident(2), "/" + ident(3)][self.page]
        assert args == {"view": "tb1-role-lease-page", "key": f"{tip}/11/22{suffix}"}
        self.page += 1
        if self.page == 2 and self.fault == "repeat":
            cursor = ident(2)
        if self.page == 3 and self.fault == "duplicate":
            ids = [ident(1)]
        row = {"point": ident(91) if self.fault == "tip" else tip, "dutyFromDaa": 11,
               "dutyUntilExclusiveDaa": 22, "fundedLeaseIds": ids, "nextAfter": cursor}
        return {"available": self.fault != "unsupported", "found": True, "nowDaa": 10, "viewJson": json.dumps(row)}


class RoleInventoryTest(unittest.TestCase):
    def test_empty_intermediate_page(self):
        self.assertEqual(inventory(InventoryRpc(), 11, 22)["fundedLeaseIds"], [ident(1), ident(4)])

    def test_reject_incomplete_or_mixed_scan(self):
        for fault in ["repeat", "duplicate", "tip", "reorg", "unsupported"]:
            with self.subTest(fault=fault), self.assertRaises(ValueError):
                inventory(InventoryRpc(fault), 11, 22)


if __name__ == "__main__":
    unittest.main()
