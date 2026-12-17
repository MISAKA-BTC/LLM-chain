import copy
from pathlib import Path
import sys
import unittest
from uuid import UUID

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import g15_recovery_readback as g15


def snapshot(block, parent, blue):
    head = dict(block=block, parent=parent, blue=blue, daa=blue, genesis="3"*128, params="4"*64,
                schedule="5"*64, utxoCommitment="6"*128, palwCommitment="7"*128)
    nodes = []
    for idx in range(1, 5):
        hdr = dict(hash=block, blueScore=blue, daaScore=blue, palwStateRoot=head["palwCommitment"],
                   utxoCommitment=head["utxoCommitment"], parentsByLevel=[[parent]])
        nodes.append(dict(node=idx, peerId=str(UUID(int=idx)), checkpoint=head.copy(),
                          snapshot=dict(checkpoint=head.copy(), courtRows=4, courtRowsSha256="8"*64,
                                        courtPrefixCounts={"FOW1G14": 1}),
                          profile=dict(profileId="9"*128,genesis=head["genesis"]), body=dict(header=hdr,parent=parent)))
    return dict(checkpoint=head,nodes=nodes)


def transfer(state):
    txid = "a"*128
    point = dict(transactionId=txid, index=0)
    coin = dict(address="misakadev:fixture", outpoint=point,
                utxoEntry=dict(amount=7, blockDaaScore=1, isCoinbase=False,scriptPublicKey="0000ff"))
    submitted = dict(schema="same-claim-replacement-transfer-submitted-v1", transactionId=txid,
                     context={"fixture":1},planSha256="b"*64,expectedOutputs=[
                         dict(address=coin["address"],amount=7,script="0000ff")])
    obs=[]
    for node in state["nodes"]:
        head = node["checkpoint"]
        node.update(transactions={txid:dict(outputs=[dict(scriptPublicKey="0000ff",value=7)])},
                    publicUtxos=[copy.deepcopy(coin)],virtualDaa=head["daa"],
                    backing=dict(available=True,sink=head["block"],virtualDaa=head["daa"],outpoints=[
                        dict(outpoint=txid+":0",present=True,amount=7,blockDaaScore=1,isCoinbase=False,
                             scriptVersion=0,scriptHex="ff")]))
        obs.append(dict(node=node["node"],acceptingBlock=head["parent"],outputs=[copy.deepcopy(coin)]))
    return dict(schema="same-claim-replacement-ordinary-acceptance-v1", submitted=submitted, observations=obs,
                source=state["checkpoint"].copy(),transactionId=txid,context=submitted["context"],planSha256="b"*64)


class TestG15(unittest.TestCase):
    def setUp(self):
        self.old = snapshot("1"*128,"c"*128,1)
        self.now = snapshot("2"*128,"1"*128,2)
        self.accept = transfer(self.now)

    def test_all_observations(self):
        checks = g15.checks_for(self.now, self.accept, self.old)
        self.assertEqual(checks.pop("selected-transfer-acceptance")["status"], "NOT_OBSERVED")
        self.assertEqual({c["status"] for c in checks.values()}, {"PASS"})

    def test_missing(self):
        self.assertEqual({c["status"] for c in g15.checks_for().values()}, {"NOT_OBSERVED"})
        self.assertEqual(g15.checks_for(self.now)["ordinary-transfer-outputs"]["status"],"NOT_OBSERVED")

    def test_foreign_tip(self):
        self.now["nodes"][2]["body"]["header"]["hash"]="e"*128
        with self.assertRaises(ValueError):
            g15.checks_for(self.now,self.accept,self.old)

    def test_wrong_parent(self):
        with self.assertRaises(ValueError):
            g15.checks_for(self.now,self.accept,snapshot("f"*128,"c"*128,1))

    def test_missing_peer(self):
        self.now["nodes"].pop()
        with self.assertRaises(ValueError):
            g15.checks_for(self.now)

    def test_false_acceptance(self):
        self.accept["selectedAcceptanceVerified"]=True
        self.now["nodes"][1]["backing"]["outpoints"][0]["present"]=False
        with self.assertRaises(ValueError):
            g15.checks_for(self.now,self.accept)

    def test_boolean_amount(self):
        self.now["nodes"][1]["backing"]["outpoints"][0]["amount"]=True
        with self.assertRaises(ValueError):
            g15.checks_for(self.now,self.accept)

    def test_court_drift(self):
        self.now["nodes"][1]["snapshot"]["courtRowsSha256"]="a"*64
        with self.assertRaises(ValueError):
            g15.checks_for(self.now)

    def test_native_selected_transfer(self):
        txid = self.accept["transactionId"]
        blocks = ["c"*128, self.now["checkpoint"]["parent"], self.now["checkpoint"]["block"]]
        groups = [dict(acceptingBlockHash=b, acceptedTransactionIds=[txid] if i == 1 else [])
                  for i, b in enumerate(blocks)]
        history = dict(addedChainBlockHashes=blocks, removedChainBlockHashes=[], acceptedTransactionIds=groups)
        receipt = dict(inclusionBlock=blocks[0], acceptingBlock=blocks[1], proofChild=blocks[2])
        proof = dict(schema="same-claim-native-worker-acceptance-proof-v1", selectedCheckpoint=self.now["checkpoint"],
                     fourNodeAcceptance=[dict(node=i, history=copy.deepcopy(history), transactions={txid: receipt})
                                         for i in range(1, 5)])
        def check():
            return g15.checks_for(self.now, self.accept, self.old, proof)["selected-transfer-acceptance"]
        self.assertEqual(check()["status"], "PASS")
        proof["fourNodeAcceptance"][3]["history"]["acceptedTransactionIds"][1]["acceptedTransactionIds"].clear()
        with self.assertRaises(ValueError):
            check()
        for row in proof["fourNodeAcceptance"]:
            row["history"] = copy.deepcopy(history)
            row["history"]["acceptedTransactionIds"][0]["acceptedTransactionIds"].append(txid)
        with self.assertRaises(ValueError):
            check()
class FirstRecoveryReadback(unittest.TestCase):
    def setUp(self):
        import g15_tb1_recovery_readback as recovery
        self.r = recovery
        self.profile = dict(genesis="1"*128,consensusParamsId="2"*64,consensusScheduleId="3"*64)
        self.identity = dict(genesis=self.profile["genesis"],params=self.profile["consensusParamsId"],schedule=self.profile["consensusScheduleId"])
        self.keys = [str(i)*128 for i in range(1,5)]
        self.old = self.snapshot("4"*128,"5"*128,9,"4"*128)
        self.new = self.snapshot("6"*128,"4"*128,10,"7"*128)
        proof = dict(pinnedBlock="7"*128,palwCommitment="a"*128,stateParent="6"*128,recoveryBlock="6"*128,
                     recoveryBlue=10,recoveryDaa=5,verifiedRecoveryTransaction="8"*128,approvedAssignment="9"*128,
                     dutyAssignment="a"*128,successorKeyCommitments=self.keys)
        self.new["reviews"] = [copy.deepcopy(proof) for _ in range(4)]

    def snapshot(self,block,parent,blue,sink):
        cp=dict(self.identity,block=block,parent=parent,daa=5,blue=blue,palwCommitment="a"*128,utxoCommitment="b"*128,parentStateRoot="c"*128)
        return dict(checkpoint=cp,nodes=[dict(self.identity,peer=str(UUID(int=i+1)),sink=sink,virtualDaa=5) for i in range(4)])

    def check(self, upper=6):
        return self.r.selected(self.old,self.new,self.profile,"8"*128,"9"*128,"a"*128,self.keys,5,upper)

    def test_native_selected_receipt_within_signed_window(self):
        self.assertEqual(self.check(),self.new["reviews"][0])
        with self.assertRaises(ValueError):
            self.check(upper=5)

    def test_sibling_block_and_repeated_peer_are_refused(self):
        self.new["checkpoint"]["parent"]="e"*128
        with self.assertRaises(ValueError):
            self.check()
        self.new["checkpoint"]["parent"]=self.old["checkpoint"]["block"]
        self.new["nodes"][3]["peer"]=self.new["nodes"][0]["peer"]
        with self.assertRaises(ValueError):
            self.check()

    def test_different_receipt_and_successor_key_are_refused(self):
        self.new["reviews"][1]["verifiedRecoveryTransaction"]="f"*128
        with self.assertRaises(ValueError):
            self.check()
        self.new["reviews"][1]["verifiedRecoveryTransaction"]="8"*128
        for r in self.new["reviews"]:
            r["successorKeyCommitments"]=[self.keys[1],*self.keys[1:]]
        with self.assertRaises(ValueError):
            self.check()

    def test_strict_native_quorum_encoding(self):
        def rows(indices):
            return bytes([len(indices)])+b"".join(bytes([i])+bytes(self.r.COMMON_SIGNATURE_BYTES) for i in indices)
        self.assertEqual(list(self.r.signature_rows(rows([0,1,3]))),[0,1,3])
        for invalid in (rows([0,1]), rows([1,1,3]), rows([0,3,1]), rows([0,1,4]), rows([0,1,3])+b"x"):
            with self.subTest(invalid=len(invalid)), self.assertRaises(ValueError):
                self.r.signature_rows(invalid)

    def test_preserved_journal_and_exact_selected_signature(self):
        import hashlib
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / "node-1/journal"
            target.mkdir(parents=True)
            assignment = "a" * 128
            body = b"approved body"
            signature = b"selected signature"
            journal = target / "testnet12-rebootstrap-authorization-generation-1"
            signed = target / f"tb1-generation-1-{assignment}.sig"
            entries = []
            for path, value in [(journal, body), (signed, signature)]:
                path.write_bytes(value)
                entries.append(dict(path=str(path.relative_to(root)), size=len(value), sha256=hashlib.sha256(value).hexdigest()))
            def check(rows, votes):
                return self.r.retained_authorizations(rows, root, body, assignment, votes)
            self.assertEqual(len(check(entries, {0: signature})), 2)
            for records, votes in [(entries, {0: b"different message!"}), (entries[:1], {0: signature}),
                                   (entries * 2, {0: signature}), (entries, {1: signature})]:
                with self.assertRaises(ValueError):
                    check(records, votes)
            journal.write_bytes(b"modified body")
            entries[0]["sha256"] = hashlib.sha256(journal.read_bytes()).hexdigest()
            with self.assertRaises(ValueError):
                check(entries, {0: signature})


class RecoveryHistoryTests(unittest.TestCase):
    def test_archive_requires_every_acceptance_group_and_accepted_body(self):
        from unittest.mock import Mock
        from g15_tb1_recovery_readback import selected_recovery_history
        genesis, award, tip, side, tx = [c * 128 for c in "12345"]
        path = dict(removedChainBlockHashes=[], addedChainBlockHashes=[award, tip],
                    acceptedTransactionIds=[dict(acceptingBlockHash=award, acceptedTransactionIds=[]),
                                            dict(acceptingBlockHash=tip, acceptedTransactionIds=[tx])])
        def block(h, parent, txid, payload="00", merged=()):
            return dict(block=dict(header=dict(hash=h), verboseData=dict(selectedParentHash=parent,
                mergeSetBluesHashes=list(merged), mergeSetRedsHashes=[]),
                transactions=[dict(verboseData=dict(transactionId=txid), payload=payload)]))
        carrier = b"TB1RCV03".hex()
        bodies = {genesis: block(genesis, None, "a"*128), award: block(award, genesis, tx, carrier),
                  tip: block(tip, award, "b"*128, merged=[side]), side: block(side, genesis, "c"*128)}
        peer = Mock()
        peer.call.side_effect = lambda name, args=None: (
            {"sink":tip} if name=="getBlockDagInfo" else path if name=="getVirtualChainFromBlock"
            else bodies[args["hash"]])
        review = dict(recoveryBlock=award, verifiedRecoveryTransaction=tx, pinnedBlock=tip)
        def scan(): return selected_recovery_history(peer, genesis, tip, review, 4)
        self.assertEqual(scan()["blocksRead"], 4)
        ids = path["acceptedTransactionIds"][1]["acceptedTransactionIds"]
        ids.append("d"*128)
        with self.assertRaisesRegex(ValueError, "missing from archived"):
            scan()
        ids[-1] = "c"*128
        bodies[side]["block"]["transactions"][0]["payload"] = carrier
        with self.assertRaisesRegex(ValueError, "acceptance differs"):
            scan()
        path["acceptedTransactionIds"].pop(0)
        with self.assertRaisesRegex(ValueError, "do not cover"):
            scan()
