"""Cross-check the native-only wallet on four archival copies."""
from copy import deepcopy
from hashlib import blake2b
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_native_pq_restore import OWNER, check_wallets
from testnet12_exec_carriers import network_domain


class NativeRestore(unittest.TestCase):
    def setUp(self):
        self.manifest = dict(nativePqTrial=dict(evmPq=False, publicDeployment=False, activationDaa=64))
        point = dict(genesis="a"*128, params="b"*64, schedule="c"*64, block="d"*128,
                     parent="e"*128, parentDaa=64, daa=65, parentStateRoot="f"*128, palwCommitment="2"*128)
        self.record = dict(checkpoint=point)
        network = network_domain("devnet-1", point["genesis"])
        address = blake2b(network+bytes.fromhex(OWNER), key=b"MISAKA/evm/account-index/v1").hexdigest()[:40]
        post = dict(owner=OWNER, selected=point["block"], daa=65, normalActive=True, account=None, nonce=0,
                    network=network.hex(), address=address, balance="00"*32,
                    evmExists=False, depositLocked=False, positionOrSettlement=False)
        self.row = dict(genesis=point["genesis"], paramsId=point["params"], scheduleId=point["schedule"],
                        committedBy=point["block"], selectedParent=point["parent"], parentDaa=64,
                        root=point["parentStateRoot"], committedRoot=point["palwCommitment"], activationDaa=64,
                        evmPq=False, selectedPostState=post, enrollmentVacant=True)

    def test_activated_snapshot_requires_all_four_nodes(self):
        check_wallets(self.manifest, self.record, [self.row]*4)
        for rows in ([self.row]*3, [self.row]*3+[dict(self.row, parentDaa=63)]):
            with self.assertRaises(ValueError):
                check_wallets(self.manifest, self.record, rows)

    def test_same_wrong_branch_or_wrong_policy_on_all_peers(self):
        for key in ("genesis", "committedBy", "paramsId", "scheduleId", "root", "committedRoot",
                    "parentDaa", "activationDaa", "selectedParent", "enrollmentVacant", "evmPq"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                check_wallets(self.manifest, self.record, [dict(self.row, **{key: 1})]*4)
        for key, value in (("owner", "3"*128), ("selected", "4"*128), ("daa", 64), ("account", {}),
                           ("normalActive", False), ("nonce", 1), ("depositLocked", True),
                           ("network", "0"*128), ("address", "0"*40), ("balance", "01"*32),
                           ("evmExists", True), ("positionOrSettlement", True)):
            bad = deepcopy(self.row)
            bad["selectedPostState"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                check_wallets(self.manifest, self.record, [bad]*4)
