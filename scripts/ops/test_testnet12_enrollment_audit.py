"""Synthetic selected chain and sealed first-enrollment records only."""
from unittest import TestCase

import test_testnet12_mad2_dispatch as fixture
import test_testnet12_selected_carrier as carrier
import testnet12_enrollment_audit as audit
from test_testnet12_selected_carrier import h


class Audit(TestCase):
    def setUp(self):
        fixture = self.chain = carrier.Selected()
        fixture.setUp()
        for key, block in fixture.blocks.items():
            block["verboseData"]["hash"] = key
        for i in (1, 2, 3):
            ids = fixture.pages[h(i)]["acceptedTransactionIds"][0]["acceptedTransactionIds"]
            parent = fixture.blocks[h(i)]["header"]["acceptedIdMerkleRoot"]
            fixture.blocks[h(i+1)]["header"]["acceptedIdMerkleRoot"] = audit.chained(parent, ids)

    def scan(self, first=None, signed=None):
        return audit.history(self.chain.peer, h(1), h(4), [first or h(31), h(32)], [signed or h(33), h(34)])

    def test_absence_including_merged_bodies_is_not_a_retry(self):
        row = self.scan()
        self.assertEqual((row["edges"], row["bodies"], row["acceptedIdsChecked"]), (3, 5, 5))
        self.assertFalse(row["resendAuthorized"])

    def test_reject_acceptance_or_any_copy_including_merge_or_tip(self):
        self.assertRaisesRegex(ValueError, "acceptance", self.scan, self.chain.id)
        self.assertRaisesRegex(ValueError, "inclusion", self.scan, signed=self.chain.digest)
        self.assertRaisesRegex(ValueError, "inclusion", self.scan,
                               signed=self.chain.blocks[h(4)]["header"]["hashMerkleRoot"])

    def test_broken_path_and_changed_merkle_roots(self):
        self.chain.blocks[h(2)]["header"]["acceptedIdMerkleRoot"] = h(87)
        self.assertRaisesRegex(ValueError, "commitment", self.scan)

    def test_wrong_rpc_hash_and_disconnected_origin(self):
        self.chain.blocks[h(5)]["verboseData"]["hash"] = h(11)
        self.assertRaisesRegex(ValueError, "wrong body", self.scan)
        self.chain.blocks[h(1)]["verboseData"]["isChainBlock"] = False
        self.assertRaisesRegex(ValueError, "off chain", self.scan)

    def test_wrong_parent_and_moving_tip(self):
        view = self.chain.blocks[h(3)]["verboseData"]
        view["selectedParentHash"] = h(1)
        self.assertRaisesRegex(ValueError, "broken selected", self.scan)
        view["selectedParentHash"] = h(2)
        self.chain.peer.call.side_effect = lambda m, *args: (
            dict(sink=h(9)) if m == "getBlockDagInfo" else self.chain.rpc(m, *args))
        self.assertRaisesRegex(ValueError, "changed audit tip", self.scan)

    def test_corrupted_merge_body(self):
        self.chain.blocks[h(5)]["transactions"][0]["mass"] = 77
        self.assertRaisesRegex(ValueError, "transaction data", self.scan)

    def test_incomplete_or_removed_history(self):
        self.chain.pages[h(2)]["removedChainBlockHashes"] = [h(11)]
        self.assertRaisesRegex(ValueError, "incomplete", self.scan)

    def test_pointer_including_partial_or_dangling_entry_prevents_clearance(self):
        f = fixture.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.publish()
        d = audit.dispatch
        req = d.document(f.calls[0])
        with d.issuer_lock():
            def read():
                return audit.installed(f.stage, f.expected, req)
            self.assertEqual(read()["hashes"], f.hashes)
            for path in (d.PACKET.parent/d.SUBMIT, d.PACKET.with_suffix(".submitted-child"),
                         d.PACKET.with_suffix(".submitted-child.tmp")):
                path.symlink_to("nothing")
                self.assertRaisesRegex(ValueError, "submission evidence", read)
                path.unlink()
            d.PACKET.write_bytes(b"{}")
            self.assertRaisesRegex(ValueError, "inconsistent", read)

    def test_require_four_consistent_reads_and_only_ibm_seal(self):
        from copy import deepcopy
        from testnet12_mad2_issuer import HOSTS
        result = dict(trail=self.scan(), inputs=2, ownerCount=4, authorized=0, phase="boundary_only")
        rows = {host: dict(result=deepcopy(result), seal=None) for host in HOSTS}
        hashes, mailbox = [h(33), h(34)], "51"*32
        rows["IBM"]["seal"] = dict(hashes=hashes, mailboxSha256=mailbox, nativeIntentObserved=False,
                                   childPointerObserved=False, resendAuthorized=False)
        self.assertEqual(audit.reconcile(rows, hashes, mailbox), rows["IBM"])
        self.assertRaises(ValueError, audit.reconcile, {"IBM": rows["IBM"]}, hashes, mailbox)
        self.assertRaises(ValueError, audit.reconcile, rows, hashes[::-1], mailbox)
        rows["seat5"]["result"]["inputs"] = 1
        self.assertRaises(ValueError, audit.reconcile, rows, hashes, mailbox)
        rows["seat5"] = deepcopy(rows["IBM"])
        self.assertRaises(ValueError, audit.reconcile, rows, hashes, mailbox)
