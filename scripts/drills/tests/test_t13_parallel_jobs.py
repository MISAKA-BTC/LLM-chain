"""Generated two-Job histories and transaction bodies. No live RPC or real paid work."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
sys.path.insert(0,str(Path(__file__).resolve().parent))
from test_t13_payment_reuse import Observer, fixtures, h, RUN
import t13_parallel_jobs as pair
from test_testnet12_selected_carrier import sample_tx


class ParallelPeer(Observer):
    def __init__(self, index):
        super().__init__(index)
        self.height = 60
        self.claims = {}
        self.cycles = {}
        self.blocks = {}
        self.path = [134,135,139,140,234,235,239,240,60,283,66]
        self.blue = {134:21,135:22,137:24,139:30,140:31,234:41,235:42,237:44,239:50,240:51,60:60,283:62,66:66}
        self.root = h(932)
        self.finished = set()
        self.absent = set()
        self.inputs = [h(998),h(999)]
        self.original_inputs = [h(995),h(996)]
        for epoch in (1,2):
            k = 100*epoch
            row = fixtures.claim(epoch)
            row.update(failedReview=None,workFaultId=None)
            row["original"]["model"] = row["offer"]["class"]
            row["original"]["accepted"]["block"] = row["original"]["block"]
            row.update(expiredUnissuedRight=None,reservation=dict(live=True,open=True))
            self.claims[row["claim"]] = row
            cycle = fixtures.fixture()[2][3]["state"]
            cycle.update(lease=deepcopy(row["lease"]), sequence=row["offer"]["sequence"],
                         cycle=h(k+500), offers=[row["offer"]])
            cycle["exec"]["accepted"] = fixtures.point(k+37,epoch*20+4)
            cycle["exec"]["slots"][0]["claim"] = row["claim"]
            cycle["certificates"][0].update(close=h(k+37), accepted=fixtures.point(k+38,epoch*20+5))
            self.cycles[row["lease"]["id"]] = cycle
        self.rebuild()

    def rebuild(self):
        for n, row in enumerate(self.claims.values()):
            offer = row["offer"]
            body = b"\x02\x00"+bytes.fromhex(offer["lease"])+bytes.fromhex(offer["job"])
            message = b"FFJOB002"+struct.pack("<I",len(body))+body
            wire = message + bytes(4627*3)
            identity = pair.offer_from_wire(wire)
            row["feeFinalization"]["offer"] = identity
            offer.update(id=identity,signingMessageBytes=str(len(message)),signingMessageSha256=hashlib.sha256(message).hexdigest())
            cycle = self.cycles[offer["lease"]]
            cycle["queue"]["offers"] = [identity]
            cycle["exec"]["slots"][0]["offer"] = identity
            tx = sample_tx()
            tx["inputs"][0]["previousOutpoint"]["transactionId"] = self.inputs[n]
            tx["payload"] = wire.hex()
            tx["verboseData"] = dict(blockHash=offer["accepted"]["block"],hash=pair.carrier.transaction_hash(tx),
                                     transactionId=pair.carrier.transaction_hash(tx,identifier=True))
            self.blocks[offer["accepted"]["block"]] = [tx]
            debit = sample_tx()
            debit["inputs"][0]["previousOutpoint"]["transactionId"] = self.original_inputs[n]
            debit["payload"] = bytes([n+1]).hex()
            source = row["original"]["block"]
            offer["originalFeePaid"] = pair.carrier.transaction_hash(debit,identifier=True)
            debit["verboseData"] = dict(blockHash=source,hash=pair.carrier.transaction_hash(debit),
                                        transactionId=offer["originalFeePaid"])
            self.blocks[source] = [debit]
        self.groups = {}
        self.roots = {134:h(9001)}
        for a,b in zip(self.path,self.path[1:]):
            ids = [tx["verboseData"]["transactionId"] for tx in self.blocks.get(h(a),[])] or [h(8000+b)]
            self.groups[b] = dict(acceptingBlockHash=h(b),acceptedTransactionIds=ids)
            self.roots[b] = pair.carrier.chained(self.roots[a],ids)

    def call(self,method,params=None):
        if method == "getVirtualChainFromBlock":
            start = self.path.index(int(params["startHash"],16))
            ids = self.path[start+1:self.path.index(self.height)+1]
            return dict(removedChainBlockHashes=[],addedChainBlockHashes=[h(n) for n in ids],
                        acceptedTransactionIds=[self.groups[n] for n in ids] if params["includeAcceptedTransactionIds"] else [])
        if method == "getBlock":
            block = params["hash"]
            n = int(block,16)
            prior = self.path[self.path.index(n)-1] if n in self.path and n != 134 else n-1
            header = dict(hash=block,blueScore=self.blue[n],daaScore=self.blue[n],utxoCommitment=h(5000+n),
                          palwStateRoot=h(932) if n==283 else h(6000+n),acceptedIdMerkleRoot=self.roots.get(n,h(91)))
            txs = self.blocks.get(block,[])
            if txs:
                header["hashMerkleRoot"] = txs[0]["verboseData"]["hash"]
            return dict(block=dict(header=header,transactions=txs,verboseData=dict(hash=block,
                        isChainBlock=self.orphan!=block,selectedParentHash=h(prior),mergeSetBluesHashes=[],mergeSetRedsHashes=[])))
        if method == "getPalwStateCarriage":
            tip = h(self.height)
            body = self.call("getBlock",dict(hash=tip))["block"]
            return dict(available=True,offset=0,totalBytes=1000,header=body["header"],
                        parentHeader=dict(hash=body["verboseData"]["selectedParentHash"]),stateRoot=body["header"]["palwStateRoot"])
        if method == "getPalwFenceSchedule":
            tip,subject,*rest = params["key"].split("/")
            assert tip == h(self.height)
            if params["view"] == pair.CLAIM:
                row = deepcopy(self.claims[subject])
                if subject not in self.finished:
                    row.update(nativeFinal=None,feeFinalization=None,courtTerminal=None,ownCertification=None)
            else:
                assert params["view"] == pair.CYCLE
                row = self.cycles[subject]
                assert rest == [row["sequence"]]
            doc = dict(self.first,kind=params["view"],state=row if subject not in self.absent else None,
                       found=subject not in self.absent,selectedBlock=tip,selectedDaa=str(self.height),selectedBlue=str(self.height),
                       nativePostStateRoot=self.root,importEpoch=str(self.epoch),consensusParamsId=RUN["consensusParamsId"],
                       consensusScheduleId=RUN["consensusScheduleId"])
            return dict(available=True,found=doc["found"],nowDaa=self.height,viewJson=json.dumps(doc))
        return super().call(method,params)


class Overlap(unittest.TestCase):
    def setUp(self):
        self.peers = [ParallelPeer(i) for i in range(4)]

    def collect(self, previous=None):
        return pair.collect(self.peers,RUN,h(2),h(130),h(230),previous)

    def advance(self):
        first = self.collect()
        for p in self.peers:
            p.height = 66
            p.finished.add(h(230))
        return first

    def test_real_body_check_and_second_final(self):
        earlier = self.advance()
        self.assertEqual(earlier["stage"],"overlap")
        result = self.collect(earlier)
        self.assertEqual(result["stage"],"second_final")
        self.assertIsNone(result["observation"]["states"][0]["nativeFinal"])
        self.assertEqual(result["observation"]["states"][1]["nativeFinal"]["claim"],h(230))
        for flag in ("faultIsolation","unattended","fundingAncestry"):
            self.assertEqual(result[flag],"not_checked")

    def test_missing_first_is_not_pending(self):
        first = self.advance()
        self.peers[2].absent.add(h(130))
        with self.assertRaisesRegex(ValueError,"missing native"):
            self.collect(first)

    def test_failure_without_final_or_court_terminal_is_not_pending(self):
        row = self.peers[3].claims[h(130)]
        for field,value in (("failedReview",dict(id=h(99))),("workFaultId",h(100))):
            row[field] = value
            with self.assertRaisesRegex(ValueError,"failure status"):
                self.collect()
            del row[field]
            with self.assertRaisesRegex(ValueError,"failure status"):
                self.collect()
            row[field] = None

    def test_shared_fee_coin_even_if_all_peers_agree(self):
        for peer in self.peers:
            peer.inputs[1] = peer.inputs[0]
            peer.rebuild()
        with self.assertRaisesRegex(ValueError,"shared or directly chained"):
            self.collect()

    def test_second_job_spends_change_from_first(self):
        for peer in self.peers:
            peer.inputs[1] = peer.blocks[h(134)][0]["verboseData"]["transactionId"]
            peer.rebuild()
        with self.assertRaisesRegex(ValueError,"directly chained"):
            self.collect()

    def test_wrong_accepted_id_tree(self):
        self.peers[-1].roots[60] = h(55)
        with self.assertRaisesRegex(ValueError,"commitment"):
            self.collect()

    def test_shared_original_funding_even_with_different_job_fees(self):
        for peer in self.peers:
            peer.original_inputs[1] = peer.original_inputs[0]
            peer.rebuild()
        with self.assertRaisesRegex(ValueError,"shared or directly chained"):
            self.collect()

    def test_original_fee_from_the_other_job_change(self):
        for peer in self.peers:
            peer.original_inputs[1] = peer.blocks[h(134)][0]["verboseData"]["transactionId"]
            peer.rebuild()
        with self.assertRaisesRegex(ValueError,"directly chained"):
            self.collect()

    def test_corrupted_signed_body(self):
        tx = self.peers[-1].blocks[h(134)][0]
        tx["inputs"][0]["signatureScript"] = "ff"
        with self.assertRaisesRegex(ValueError,"signature hash"):
            self.collect()

    def test_first_already_final(self):
        self.peers[0].finished.add(h(130))
        with self.assertRaisesRegex(ValueError,"unresolved"):
            self.collect()

    def test_closed_or_expired_claim_is_not_pending(self):
        row=self.peers[0].claims[h(130)]
        for flag in ("live","open"):
            row["reservation"][flag] = False
            with self.assertRaisesRegex(ValueError,"unresolved"):
                self.collect()
            row["reservation"][flag] = True
        row["expiredUnissuedRight"] = dict(reservation=h(138))
        with self.assertRaisesRegex(ValueError,"unresolved"):
            self.collect()

    def test_eighth_peer_reorg(self):
        self.peers.extend(ParallelPeer(n) for n in range(4,8))
        earlier = self.advance()
        self.assertEqual(len(self.collect(earlier)["nodes"]),8)
        self.peers[7].orphan = h(60)
        with self.assertRaisesRegex(ValueError,"not selected"):
            self.collect(earlier)

    def test_import_drift(self):
        earlier = self.advance()
        self.peers[-1].epoch += 1
        with self.assertRaisesRegex(ValueError,"different or resolved"):
            self.collect(earlier)

    def test_previous_root_requires_child_commitment(self):
        previous = self.advance()
        previous["observation"]["root"] = h(721)
        with self.assertRaisesRegex(ValueError,"child commitment"):
            self.collect(previous)

    def test_reversed_order(self):
        with self.assertRaisesRegex(ValueError,"order reversed"):
            pair.collect(self.peers,RUN,h(2),h(230),h(130))

    def test_missing_second_final(self):
        previous = self.advance()
        self.peers[0].finished.clear()
        with self.assertRaises(pair.resident.Unobserved):
            self.collect(previous)


if __name__ == "__main__":
    unittest.main()
