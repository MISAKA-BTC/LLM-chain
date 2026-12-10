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
