from copy import deepcopy
from unittest import TestCase
from unittest.mock import Mock

import testnet12_selected_carrier as sc


def h(n):
    return f"{n:02x}"*64


def sample_tx():
    return dict(version=0, inputs=[dict(previousOutpoint=dict(transactionId=h(7), index=1),
                signatureScript="020101", sigOpCount=1, sequence=3)],
                outputs=[dict(value=13, scriptPublicKey="0002ac")], lockTime=5,
                subnetworkId="4b"+"00"*19, gas=0, payload="01008c", mass=2)


class Selected(TestCase):
    def setUp(self):
        self.tx = sample_tx()
        self.id = sc.transaction_hash(self.tx, identifier=True)
        self.digest = sc.transaction_hash(self.tx)
        self.pages = {}
        self.blocks = {}
        for index in [1,2,3,4,5]:
            block = h(index)
            tx = sample_tx()
            tx["inputs"][0]["sequence"] = 3 if index == 5 else index+10
            digest = sc.transaction_hash(tx)
            tx["verboseData"] = dict(hash=digest, transactionId=sc.transaction_hash(tx, identifier=True), blockHash=block)
            self.blocks[block] = dict(header=dict(hash=block, hashMerkleRoot=digest, daaScore=31900+index,
                                                 acceptedIdMerkleRoot=h(90+index)), transactions=[tx],
                                      verboseData=dict(isChainBlock=index!=5, selectedParentHash=h(index-1),
                                                       mergeSetBluesHashes=[], mergeSetRedsHashes=[]))
            if index in (1,2,3):
                ids = [h(8), self.id, h(9)] if index==2 else [h(99)]
                self.pages[block] = dict(removedChainBlockHashes=[], addedChainBlockHashes=[h(index+1)],
                     acceptedTransactionIds=[dict(acceptingBlockHash=h(index+1),acceptedTransactionIds=ids)])
        for n in (1, 2, 3):
            ids = self.pages[h(n)]["acceptedTransactionIds"][0]["acceptedTransactionIds"]
            prior = self.blocks[h(n)]["header"]["acceptedIdMerkleRoot"]
            self.blocks[h(n+1)]["header"]["acceptedIdMerkleRoot"] = sc.chained(prior, ids)
        self.blocks[h(3)]["verboseData"]["mergeSetRedsHashes"]=[h(5)]
        self.peer = Mock()
        self.peer.call.side_effect = self.rpc

    def rpc(self, method, args=None):
        if method == "getBlockDagInfo":
            return dict(sink=h(4))
        if method == "getBlock":
            return dict(block=self.blocks[args["hash"]])
        self.assertEqual(method, "getVirtualChainFromBlock")
        return self.pages[args["startHash"]]

    def receipt(self):
        return sc.receipt(self.peer, h(1), h(4), self.id, self.digest)

    def test_separate_source_and_acceptance_across_pages(self):
        result = self.receipt()
        self.assertEqual(result["sources"], [h(5)])
        self.assertEqual(result["acceptingBlock"], h(3))
        self.assertEqual(result["acceptedCount"], 3)
        self.assertIsNone(sc.receipt(self.peer,h(1),h(4),h(100),h(101)))

    def test_verified_index_rejects_duplicate_identity_and_wrong_pair(self):
        block = self.blocks[h(5)]
        tx = deepcopy(block['transactions'][0])
        tx['mass'] += 1
        digest = sc.transaction_hash(tx)
        tx['verboseData']['hash'] = digest
        block['transactions'].append(tx)
        block['header']['hashMerkleRoot'] = sc.root([bytes.fromhex(s) for s in (self.digest,digest)],sc.BODY).hex()
        with self.assertRaisesRegex(ValueError,'ambiguous'):
            sc.batch_receipts(self.peer,h(1),h(4),{self.id:self.digest})
        block['transactions'] = [tx]
        block['header']['hashMerkleRoot'] = digest
        with self.assertRaisesRegex(ValueError,'different signed'):
            sc.batch_receipts(self.peer,h(1),h(4),{self.id:self.digest})

    def test_batch_keeps_later_merge_validation_and_live_sink_for_absence(self):
        self.blocks[h(3)]['verboseData']['mergeSetBluesHashes'] = [h(6)]
        later = self.blocks[h(6)] = deepcopy(self.blocks[h(5)])
        later['header']['hash'] = h(6)
        with self.assertRaisesRegex(ValueError,'signature hash or block'):
            sc.batch_receipts(self.peer,h(1),h(4),{self.id:self.digest})
        self.blocks[h(3)]['verboseData']['mergeSetBluesHashes'] = []
        tips = iter([h(4), h(10)])
        self.peer.call.side_effect = lambda m,p=None: dict(sink=next(tips)) if m=='getBlockDagInfo' else self.rpc(m,p)
        with self.assertRaisesRegex(ValueError,'changed carrier sink'):
            sc.batch_receipts(self.peer,h(1),h(4),{self.id:self.digest,h(100):h(101)})

    def test_id_does_not_cover_signatures_or_mass(self):
        for key in ("mass","signatureScript","sigOpCount"):
            altered = deepcopy(self.tx)
            if key == "mass":
                altered[key] += 1
            else:
                altered["inputs"][0][key] = "00" if key == "signatureScript" else 2
            self.assertEqual(sc.transaction_hash(altered,identifier=True), self.id)
            new = sc.transaction_hash(altered)
            self.assertNotEqual(new, self.digest)
            altered["verboseData"] = dict(transactionId=self.id,hash=new,blockHash=h(5))
            self.blocks[h(5)]["transactions"] = [altered]
            self.blocks[h(5)]["header"]["hashMerkleRoot"] = new
            self.assertRaisesRegex(ValueError, "different signed carrier", self.receipt)

    def test_later_conflict_or_reorg_invalidates_a_match(self):
        page = self.pages[h(3)]
        original = deepcopy(page)
        for key, value in (("acceptedTransactionIds",[dict(acceptingBlockHash=h(4),acceptedTransactionIds=[self.id])]),
                           ("removedChainBlockHashes",[h(1)]), ("acceptedTransactionIds", []),
                           ("addedChainBlockHashes",[h(1)])):
            page.update(deepcopy(original))
            page[key] = value
            self.assertRaises(ValueError,self.receipt)

    def test_multi_block_page_commits_through_pinned_sink(self):
        page = self.pages[h(1)]
        for n in (2, 3):
            for key in ("addedChainBlockHashes", "acceptedTransactionIds"):
                page[key].extend(self.pages[h(n)][key])
        self.assertEqual(self.receipt()["acceptingBlock"], h(3))
        self.blocks[h(4)]["verboseData"]["selectedParentHash"] = h(1)
        self.assertRaisesRegex(ValueError, "page commitment", self.receipt)

    def test_unrelated_page_tampering_invalidates_positive_and_negative_receipts(self):
        for n in (1, 3):
            group = self.pages[h(n)]["acceptedTransactionIds"][0]
            group["acceptedTransactionIds"] = [h(98)]
            with self.subTest(page=n):
                self.assertRaises(ValueError, self.receipt)
                self.assertRaises(ValueError, sc.receipt, self.peer, h(1), h(4), h(100), h(101))
            group["acceptedTransactionIds"] = [h(99)]

    def test_removed_start_invalidates_an_otherwise_complete_receipt(self):
        self.blocks[h(1)]["verboseData"]["isChainBlock"] = False
        self.assertRaises(ValueError, self.receipt)

    def test_requires_both_roots_and_real_source(self):
        for block, field in ((h(5),"hashMerkleRoot"), (h(2),"acceptedIdMerkleRoot"), (h(3),"acceptedIdMerkleRoot")):
            header = self.blocks[block]["header"]
            old = header[field]
            header[field] = h(7)
            self.assertRaises(ValueError,self.receipt)
            header[field] = old
        self.blocks[h(3)]["verboseData"]["mergeSetRedsHashes"]=[]
        self.assertRaises(ValueError,self.receipt)
