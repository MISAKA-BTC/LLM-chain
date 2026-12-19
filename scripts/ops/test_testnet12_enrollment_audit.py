"""Synthetic selected chain and sealed first-enrollment records only."""
from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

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
            block["header"]["parentsByLevel"] = [[block["verboseData"]["selectedParentHash"]]]
            block["verboseData"]["mergeSetBluesHashes"] = [block["verboseData"]["selectedParentHash"]]
        # Block 5 is a losing sibling of 2, merged by 3.
        fixture.blocks[h(5)]["verboseData"]["selectedParentHash"] = h(1)
        fixture.blocks[h(5)]["header"]["parentsByLevel"] = [[h(1)]]
        fixture.blocks[h(3)]["header"]["parentsByLevel"][0].append(h(5))
        self.dag = dict(sink=h(4), virtualDaaScore=31904, tipHashes=[h(4)], virtualParentHashes=[h(4)])
        fixture.peer.call.side_effect = lambda m, *args: (
            self.dag if m == "getBlockDagInfo" else fixture.rpc(m, *args))
        for i in (1, 2, 3):
            ids = fixture.pages[h(i)]["acceptedTransactionIds"][0]["acceptedTransactionIds"]
            ids[:] = [fixture.blocks[h(i)]["transactions"][0]["verboseData"]["transactionId"]]
            if i == 2:
                ids.append(fixture.id)
            parent = fixture.blocks[h(i)]["header"]["acceptedIdMerkleRoot"]
            fixture.blocks[h(i+1)]["header"]["acceptedIdMerkleRoot"] = audit.chained(parent, ids)

    def scan(self, first=None, signed=None):
        return audit.history(self.chain.peer, h(1), h(4), [first or h(31), h(32)], [signed or h(33), h(34)])

    def test_single_vote_scope_is_distinct_and_checks_both_identifiers(self):
        args = (self.chain.peer, h(1), h(4))
        self.assertRaises(ValueError, audit.history, *args, [h(31)], [h(33)])
        self.assertRaises(ValueError, audit.vote_history, *args, [h(31), h(32)], [h(33), h(34)])
        self.assertRaises(ValueError, audit.vote_history, *args, [self.chain.id], [h(33)])
        self.assertRaises(ValueError, audit.vote_history, *args, [h(31)], [self.chain.digest])
        report = audit.vote_history(*args, [h(31)], [h(33)])
        self.assertEqual(report["matchedTransactions"], 0)
        self.assertFalse(report["resendAuthorized"])

    def segment(self, tip, prefix=None):
        self.dag.update(sink=tip, tipHashes=[tip], virtualParentHashes=[tip])
        return audit.history(self.chain.peer, h(1), tip, [h(31), h(32)], [h(33), h(34)], prefix=prefix)

    def test_split_on_either_side_of_merge_matches_full_history(self):
        full = self.segment(h(4))
        for anchor in (h(2), h(3)):
            prefix = self.segment(anchor)
            row = self.segment(h(4), prefix)
            self.assertEqual(row["segmentStart"], anchor)
            self.assertEqual(row["firstSelectedChild"], h(2))
            self.assertEqual(full["firstSelectedChild"], h(2))
            for k in ("edges", "bodies", "acceptedIdsChecked", "chainSha256", "tipCommitment"):
                self.assertEqual(row[k], full[k])
            self.assertEqual(row["segmentEdges"] + prefix["edges"], full["edges"])
            self.assertEqual(row["segmentBodies"] + prefix["bodies"], full["bodies"] + 1)
            self.assertFalse(row["resendAuthorized"])

    def test_cannot_substitute_first_child_on_resume(self):
        prefix = self.segment(h(3))
        prefix["firstSelectedChild"] = h(5)
        self.assertRaisesRegex(ValueError, "changed history", self.segment, h(4), prefix)

    def test_repeated_merge_even_across_checkpoint(self):
        prefix = self.segment(h(3))
        self.assertEqual(prefix["mergedBlocks"], [h(5)])
        block = self.chain.blocks[h(4)]
        block["header"]["parentsByLevel"][0].append(h(5))
        block["verboseData"]["mergeSetRedsHashes"].append(h(5))
        for prior in (None, prefix):
            self.assertRaisesRegex(ValueError, "previously merged", self.segment, h(4), prior)
        prefix["mergedBlocks"] = []
        self.assertRaisesRegex(ValueError, "changed history", self.segment, h(4), prefix)

    def test_resume_rejects_reorg_and_changed_anchor(self):
        prefix = self.segment(h(2))
        anchor = self.chain.blocks[h(2)]
        anchor["verboseData"]["isChainBlock"] = False
        self.assertRaisesRegex(ValueError, "off chain", self.segment, h(4), prefix)
        anchor["verboseData"]["isChainBlock"] = True
        anchor["header"]["acceptedIdMerkleRoot"] = h(90)
        self.assertRaisesRegex(ValueError, "changed history", self.segment, h(4), prefix)

    def test_resume_rejects_changed_merge_at_the_checkpoint_itself(self):
        prefix = self.segment(h(3))
        view = self.chain.blocks[h(3)]["verboseData"]
        for blues, reds in [([h(2)], []), ([h(2), h(5)], []), ([h(2)], [h(6)])]:
            with self.subTest(blues=blues, reds=reds):
                view.update(mergeSetBluesHashes=blues, mergeSetRedsHashes=reds)
                self.assertRaisesRegex(ValueError, "changed history", self.segment, h(4), prefix)

    def test_resume_rechecks_merged_transaction_and_side_frontier(self):
        prefix = self.segment(h(2))
        self.chain.blocks[h(5)]["transactions"][0]["mass"] += 1
        self.assertRaisesRegex(ValueError, "transaction data", self.segment, h(4), prefix)
        self.chain.blocks[h(5)]["transactions"][0]["mass"] -= 1
        self.add_side()
        self.chain.blocks[h(6)]["transactions"][0]["mass"] += 1
        with self.assertRaisesRegex(ValueError, "transaction data"):
            audit.history(self.chain.peer, h(1), h(4), [h(31), h(32)], [h(33), h(34)], prefix=prefix)

    def test_long_path_preserves_each_segment_budget(self):
        parent = h(4)
        carried = self.chain.blocks[parent]["transactions"][0]["verboseData"]["transactionId"]
        for n in range(5, 525):
            key = f"{n:0128x}"
            block = self.chain.blocks[key] = deepcopy(self.chain.blocks[h(4)])
            block["header"].update(hash=key, parentsByLevel=[[parent]], daaScore=31900+n,
                                   acceptedIdMerkleRoot=audit.chained(
                                       self.chain.blocks[parent]["header"]["acceptedIdMerkleRoot"], [carried]))
            block["verboseData"].update(hash=key, selectedParentHash=parent, mergeSetBluesHashes=[parent])
            block["transactions"][0]["verboseData"]["blockHash"] = key
            self.chain.pages[parent] = dict(removedChainBlockHashes=[], addedChainBlockHashes=[key],
                acceptedTransactionIds=[dict(acceptingBlockHash=key, acceptedTransactionIds=[carried])])
            parent = key
        self.assertRaisesRegex(ValueError, "body budget", self.segment, parent)
        for cut in (128, 384):
            row = self.segment(parent, self.segment(f"{cut:0128x}"))
            self.assertEqual((row["edges"], row["bodies"], row["acceptedIdsChecked"]), (523, 525, 524))
            if cut == 128:
                expected = row["chainSha256"]
            self.assertEqual(row["chainSha256"], expected)

    def test_absence_including_merged_bodies_is_not_a_retry(self):
        row = self.scan()
        self.assertEqual((row["edges"], row["bodies"], row["acceptedIdsChecked"]), (3, 5, 4))
        self.assertFalse(row["resendAuthorized"])

    def test_reject_acceptance_or_any_copy_including_merge_or_tip(self):
        self.assertRaisesRegex(ValueError, "acceptance", self.scan, self.chain.id)
        self.assertRaisesRegex(ValueError, "inclusion", self.scan, signed=self.chain.digest)
        self.assertRaisesRegex(ValueError, "inclusion", self.scan,
                               signed=self.chain.blocks[h(4)]["header"]["hashMerkleRoot"])

    def test_consistent_root_cannot_substitute_for_missing_source(self):
        prefix = self.segment(h(3))
        ids = self.chain.pages[h(3)]["acceptedTransactionIds"][0]["acceptedTransactionIds"]
        # The accepting child's own transaction cannot explain this edge.
        ids[:] = [self.chain.blocks[h(4)]["transactions"][0]["verboseData"]["transactionId"]]
        self.chain.blocks[h(4)]["header"]["acceptedIdMerkleRoot"] = audit.chained(
            self.chain.blocks[h(3)]["header"]["acceptedIdMerkleRoot"], ids)
        self.assertRaisesRegex(ValueError, "without a verified", self.segment, h(4))
        self.assertRaisesRegex(ValueError, "without a verified", self.segment, h(4), prefix)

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

    def test_unaccepted_direct_parent_cannot_disappear_from_both_merge_lists(self):
        anchor = self.segment(h(2))
        view = self.chain.blocks[h(3)]["verboseData"]
        for blue, red in (([2], []), ([2, 5], [5]), ([2], [5, 5]), ([2], [3, 5]), ([5, 2], [])):
            view.update(mergeSetBluesHashes=list(map(h, blue)), mergeSetRedsHashes=list(map(h, red)))
            self.assertRaisesRegex(ValueError, "merge", self.segment, h(4), anchor)

    def test_merged_ancestry_is_connected_and_every_body_is_examined(self):
        block = self.chain.blocks[h(3)]
        block["verboseData"]["mergeSetBluesHashes"].append(h(6))
        self.assertRaisesRegex(ValueError, "disconnected merge", self.scan)
        child = self.chain.blocks[h(6)] = deepcopy(self.chain.blocks[h(5)])
        child["header"].update(hash=h(6), parentsByLevel=[[h(5)]])
        child["verboseData"].update(hash=h(6), selectedParentHash=h(5))
        child["transactions"][0]["verboseData"]["blockHash"] = h(6)
        block["header"]["parentsByLevel"] = [[h(6), h(2)]]
        self.assertEqual(self.scan()["bodies"], 6)
        self.chain.blocks[h(5)]["transactions"][0]["mass"] += 1
        self.assertRaisesRegex(ValueError, "transaction data", self.scan)
        self.chain.blocks[h(5)]["transactions"][0]["mass"] -= 1
        self.chain.blocks[h(5)]["header"]["parentsByLevel"] = [[h(6)]]
        self.chain.blocks[h(5)]["verboseData"]["selectedParentHash"] = h(6)
        self.assertRaisesRegex(ValueError, "cycle", self.scan)

    def test_unlisted_intermediate_merge_parent_cannot_hide_a_body(self):
        # 3 lists direct parent 6, but omits its parent 5 from both colors.
        child = self.chain.blocks[h(6)] = deepcopy(self.chain.blocks[h(5)])
        child["header"].update(hash=h(6), parentsByLevel=[[h(5)]])
        child["verboseData"].update(hash=h(6), selectedParentHash=h(5))
        child["transactions"][0]["verboseData"]["blockHash"] = h(6)
        merge = self.chain.blocks[h(3)]
        merge["header"]["parentsByLevel"] = [[h(2), h(6)]]
        merge["verboseData"]["mergeSetRedsHashes"] = [h(6)]
        self.assertRaisesRegex(ValueError, "unlisted merge", self.scan)
        prefix = self.segment(h(2))
        self.assertRaisesRegex(ValueError, "unlisted merge", self.segment, h(4), prefix)

    def test_corrupted_merge_body(self):
        self.chain.blocks[h(5)]["transactions"][0]["mass"] = 77
        self.assertRaisesRegex(ValueError, "transaction data", self.scan)

    def add_side(self):
        for key, parent in [(6, 2), (7, 6), (8, 6)]:
            b = self.chain.blocks[h(key)] = deepcopy(self.chain.blocks[h(5)])
            b["verboseData"].update(hash=h(key), selectedParentHash=h(parent))
            b["header"].update(hash=h(key), parentsByLevel=[[h(parent)]])
            b["transactions"][0]["verboseData"]["blockHash"] = h(key)
        self.dag["tipHashes"] += [h(7), h(8)]

    def test_unmerged_branch_with_shared_parent_and_concealed_transaction(self):
        self.add_side()
        row = self.scan()
        self.assertEqual((row["sideBodies"], row["bodyTips"], row["bodies"]), (3, 3, 8))
        tx = self.chain.blocks[h(6)]["transactions"][0]
        tx["inputs"][0]["sequence"] += 1
        digest = audit.transaction_hash(tx)
        tx["verboseData"].update(transactionId=audit.transaction_hash(tx, identifier=True), hash=digest)
        self.chain.blocks[h(6)]["header"]["hashMerkleRoot"] = digest
        self.assertRaisesRegex(ValueError, "possible inclusion", self.scan, signed=digest)

    def test_different_transaction_using_reserved_input_or_committee(self):
        self.add_side()
        tx = self.chain.blocks[h(6)]["transactions"][0]
        for variant in ("committee", "fee"):
            if variant == "committee":
                tx["payload"] = b"MAD2AU01".hex()
            else:
                tx["payload"] = "cd"
                key, i = audit.c.CONSENT_FEE_INPUT.split(":")
                tx["inputs"][0]["previousOutpoint"] = dict(transactionId=key, index=int(i))
            digest = audit.transaction_hash(tx)
            tx["verboseData"].update(transactionId=audit.transaction_hash(tx, identifier=True), hash=digest)
            self.chain.blocks[h(6)]["header"]["hashMerkleRoot"] = digest
            self.assertRaisesRegex(ValueError, "other enrollment|conflicting fee", self.scan)

    def test_old_side_branch_stops_only_at_verified_earlier_selected_junction(self):
        self.add_side()
        self.chain.blocks[h(1)]["verboseData"]["blueScore"] = 100
        side = self.chain.blocks[h(6)]
        side["header"]["parentsByLevel"] = [[h(9)]]
        side["verboseData"]["selectedParentHash"] = h(9)
        anchor = self.chain.blocks[h(9)] = deepcopy(self.chain.blocks[h(1)])
        anchor["verboseData"]["hash"] = anchor["header"]["hash"] = h(9)
        anchor["transactions"][0]["verboseData"]["blockHash"] = h(9)
        self.assertRaisesRegex(ValueError, "unexpected selected", self.scan)
        anchor["verboseData"]["blueScore"] = 99
        row = self.scan()
        self.assertEqual((row["sideBodies"], row["priorJunctions"], row["bodies"]), (3, 1, 9))
        anchor["header"]["hashMerkleRoot"] = h(10)
        self.assertRaisesRegex(ValueError, "body commitment", self.scan)

    def test_earlier_inventory_is_exact_and_does_not_hide_subsequent_blocks(self):
        self.add_side()
        b = self.chain.blocks[h(6)]
        b["header"].update(daaScore=31888, blueScore=20)
        row = dict(chain=False, block=h(6), parent=h(2), daa=31888, blue=20, txs=1)
        before = audit.canonical([[row]] * 4)
        def read():
            return audit.history(self.chain.peer, h(1), h(4), [h(31), h(32)], [h(33), h(34)], before=before)
        self.assertRaisesRegex(ValueError, "wrong pre-issuance", read)
        with patch.object(audit, "PRE_ISSUE_SHA256", audit.sha256(before).hexdigest()):
            result = read()
            self.assertEqual((result["priorTips"], result["sideBodies"]), ([h(6)], 2))
            b["header"]["daaScore"] -= 1
            self.assertRaisesRegex(ValueError, "changed pre-issuance", read)
            b["header"]["daaScore"] += 1
            b["transactions"][0]["mass"] += 1
            self.assertRaisesRegex(ValueError, "transaction data", read)

    def test_cycle_or_unlinked_side_view(self):
        self.add_side()
        branch = self.chain.blocks[h(6)]
        branch["header"]["parentsByLevel"] = [[h(8)]]
        self.assertRaisesRegex(ValueError, "unresolved side", self.scan)
        branch["verboseData"]["selectedParentHash"] = h(8)
        self.assertRaisesRegex(ValueError, "cycle", self.scan)

    def test_partial_or_changing_side_view(self):
        self.add_side()
        observed = iter((self.dag, dict(self.dag, tipHashes=[h(4)])))
        self.chain.peer.call.side_effect = lambda m, *args: (
            next(observed) if m == "getBlockDagInfo" else self.chain.rpc(m, *args))
        self.assertRaisesRegex(ValueError, "changed audit frontier", self.scan)
        observed = iter((dict(self.dag, tipHashes=[]),))
        self.assertRaisesRegex(ValueError, "invalid frontier", self.scan)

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
            extra = d.PACKET.parent / ".partial"
            extra.touch()
            self.assertRaisesRegex(ValueError, "unexpected file", read)
            extra.unlink()
            d.PACKET.write_bytes(d.PACKET.read_bytes() + b"\n")
            self.assertRaisesRegex(ValueError, "inconsistent", read)
            d.PACKET.write_bytes(b"{}")
            self.assertRaisesRegex(ValueError, "inconsistent", read)

    def test_require_four_consistent_reads_and_only_ibm_seal(self):
        from testnet12_mad2_issuer import HOSTS
        result = dict(trail=self.scan(), inputs=2, inputSha256=audit.FEE_INPUTS, ownerCount=4, authorized=0, phase="boundary_only")
        rows = {host: dict(result=deepcopy(result), seal=None, priorTips=[]) for host in HOSTS}
        hashes, mailbox = [h(33), h(34)], "51"*32
        rows["IBM"]["seal"] = dict(hashes=hashes, mailboxSha256=mailbox, nativeIntentObserved=False,
                                   childPointerObserved=False, resendAuthorized=False)
        self.assertEqual(audit.reconcile(rows, hashes, mailbox)["result"], result)
        altered = deepcopy(rows)
        for row in altered.values():
            row["result"]["inputSha256"] = "ff"*32
        self.assertRaisesRegex(ValueError, "reserved enrollment inputs", audit.reconcile, altered, hashes, mailbox)
        rows["IBM"]["priorTips"] = [h(11)]
        self.assertRaisesRegex(ValueError, "unrecognized", audit.reconcile, rows, hashes, mailbox)
        rows["IBM"]["priorTips"] = []
        self.assertRaises(ValueError, audit.reconcile, {"IBM": rows["IBM"]}, hashes, mailbox)
        self.assertRaises(ValueError, audit.reconcile, rows, hashes[::-1], mailbox)
        rows["seat5"]["result"]["inputs"] = 1
        self.assertRaises(ValueError, audit.reconcile, rows, hashes, mailbox)
        rows["seat5"] = deepcopy(rows["IBM"])
        self.assertRaises(ValueError, audit.reconcile, rows, hashes, mailbox)
