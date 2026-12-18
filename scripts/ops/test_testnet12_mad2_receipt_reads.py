"""Synthetic first submission. The only signatures are over an isolated test domain."""
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
import struct
import unittest
from unittest.mock import patch

import test_testnet12_mad2_consent as fixture
import testnet12_mad2_ballots as ballots
import testnet12_mad2_consent as consent
import testnet12_mad2_receipt_reads as op

follow = op.follow


def proof(block, collection, preimage, rows):
    root = blake2b(preimage,key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
    return dict(available=True,blockHash=block,collection=collection,statePreimage=preimage.hex(),
                header=dict(hash=block,palwStateRoot=root),rows=rows)


def kernel(block, records):
    items = []
    aux = blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    aux.update(struct.pack("<Q",len(records)))
    for key,value in sorted(records.items()):
        key = bytes([212])+struct.pack("<I",len(key))+key
        aux.update(key+struct.pack("<I",len(value))+value)
        items.append(dict(key=key.hex(),value=value.hex()))
    return proof(block,"kernel-aux-v32",b"kernel-route/v1"+bytes(64)+aux.digest(),items)


@unittest.skipUnless(fixture.MLDSA87PrivateKey, "requires ML-DSA-87")
class ReceiptReads(unittest.TestCase):
    def setUp(self):
        x = fixture.CommitteeAudit()
        x.setUp()
        f = self.f = x.f
        self.models = [f"{i:0128x}" for i in range(1,8)]
        self.capture, self.replay = op.Capture(self), op.Replay()
        self.calls = []
        self.stage = f.stage
        self.anchor = f.stage["adoption_anchor"]
        self.edge = f.parent["parent"]
        self.before = kernel(self.edge,{})
        self.anchor["palw_state"] = self.before["header"]["palwStateRoot"]
        records = x.rows
        records[follow.gate.MAD2_EXACT["boundary"]] = follow.encoded(f.stage)
        reg = follow.gate.MAD2_EXACT["registration"]
        records[reg] = bytes.fromhex(f.intent()["enrollment"]["stageId"]) + records[reg][64:]
        for tx,key in zip(f.txs,(op.ENROLLMENT_INPUT,op.CONSENT_FEE_INPUT)):
            txid,index = key.split(":")
            tx["inputs"][0]["previousOutpoint"] = dict(transactionId=txid,index=int(index))
        self.authority = dict(ballots.roster(x.raw)[0],block=f.parent["block"])
        isolated = sha3_512(b"testnet12-isolated-receipt-reads").hexdigest()
        self.assertNotEqual(isolated,fixture.terms.TESTNET12_GENESIS)
        self.enterContext(patch.object(fixture.terms,"TESTNET12_GENESIS",isolated))
        messages = fixture.terms.consent_messages(32000,x.raw)
        owner_rows,links = [],[]
        opening = bytearray(records[f.key])
        root = blake2b(key=b"misaka-palw/state-v2/collection/v1")
        root.update(struct.pack("<Q",5)+b"bonds"+struct.pack("<Q",4))
        for i,seat in enumerate(x.seats):
            key = fixture.MLDSA87PrivateKey.generate()
            public = key.public_key().public_bytes_raw()
            end = f.offset+(i+1)*(68+2*2592+4627)
            opening[end-4627:end] = key.sign(bytes.fromhex(messages[i]["message"]),consent.CONTEXT)
            value = struct.pack("<I",2592)+public+bytes.fromhex(x.operators[i])
            bond = consent.outpoint(seat)
            for part in (bond,value):
                root.update(struct.pack("<Q",len(part))+part)
            owner_rows.append(dict(key=bond.hex(),value=value.hex()))
            owner = blake2b(struct.pack("<Q",2592)+public,key=b"misaka-palw/state-v2/operator-id/v1").hexdigest()
            links.append(dict(ownerKeyId=owner,operator=x.operators[i]))
        self.enterContext(patch.object(consent,"GENESIS_BINDINGS",consent.digest(links)))
        self.bonds = proof(f.parent["block"],"bonds",b"\x16\0"+root.digest()+bytes(640),owner_rows)
        records[f.key] = bytes(opening)
        f.txs[1]["payload"] = (b"MAD2BD01"+opening[f.offset:]).hex()
        f.refresh_commitments()
        self.intent = f.intent()
        self.intent["enrollment"]["reviewedParent"] = self.anchor["block"]
        self.intent = follow.read_intent(op.canonical(self.intent),sha256(op.canonical(self.intent)).hexdigest(),
                                         self.intent["packetBlake2b"],0)
        self.commit = kernel(f.child["block"],records)
        self.cp = dict(f.child,parentDaa=f.parent["daa"],palwCommitment=self.commit["header"]["palwStateRoot"],
                       parentStateRoot=self.commit["header"]["palwStateRoot"])
        self.spent = True
        self.extra = False

    def call(self, method, p):
        self.calls.append((method,p))
        f = self.f
        if method == "getBlock":
            block = p["hash"]
            if p["includeTransactions"]:
                self.assertEqual(block,f.parent["block"])
                return dict(block=deepcopy(f.body))
            parent,daa,blue,root = {
                self.anchor["block"]: ("af"*64,31999,60000,"fa"*64),
                self.edge: (self.anchor["block"],32000,60001,self.anchor["palw_state"]),
                f.parent["block"]: (self.edge,32001,60002,self.bonds["header"]["palwStateRoot"]),
                f.child["block"]: (f.parent["block"],32001,60003,self.cp["palwCommitment"]),
            }[block]
            return dict(block=dict(header=dict(hash=block,daaScore=daa,blueScore=blue,palwStateRoot=root,
                      acceptedIdMerkleRoot=f.child["acceptedIdMerkleRoot"],utxoCommitment="ce"*64),verboseData=dict(hash=block,isChainBlock=True,selectedParentHash=parent)))
        if method == "getPalwStateProof":
            return deepcopy({self.edge:self.before,f.parent["block"]:self.bonds,f.child["block"]:self.commit}[p["blockHash"]])
        if method == "getVirtualChainFromBlock":
            if p["includeAcceptedTransactionIds"]:
                return deepcopy(f.path)
            return dict(removedChainBlockHashes=[],addedChainBlockHashes=[self.edge])
        if method == "getPalwAcceptanceReads":
            return dict(available=True,virtualDaa=32001,sink=self.cp["block"],reserveBalances=[],
                        outpoints=[dict(outpoint=k,present=not self.spent) for k in p["outpoints"]])
        self.assertEqual(method,"getPalwFenceSchedule")
        model = dict(model=p["key"], authorized=True,miningAuthorized=True,effectiveAdmissionYes=None,
                     marketExists=True,marketMigrationPending=False,marketMigrationWaitingClaim=None,
                     stopped=False,burnPaused=False,selectedEpochAllocation=None,selectedAllocationEpoch=7,
                     nextAllocationBoundaryDaa=33000,extra=self.extra)
        view = dict(kind="palwMad2Admission",selectedBlock=self.cp["block"],selectedDaa=32001,nowDaa=32002,
                    commonAdmissionActive=True,authorityEnrolled=True,model=model,authority=self.authority)
        return dict(available=True,found=True,nowDaa=32002,viewJson=op.canonical(view).decode())

    def read(self):
        return self.capture.read(self.cp,32001,self.models,self.stage)

    def check(self, rows):
        return self.replay.read(rows,self.cp,32001,self.models,self.stage,self.intent)

    def test_every_read_and_every_signature_is_repeated(self):
        with patch.object(consent,"check_signatures",wraps=consent.check_signatures) as verify:
            first = self.read()
            result = self.check(first)
            pair = result["history"]["pair"]
            self.assertTrue(pair["ownerSignaturesIndependentlyVerified"])
            self.assertTrue(pair["submission"]["feeInputsAbsent"])
            self.assertEqual(pair["originalServiceLotIndexes"],[1]*4)
            second = self.read()
            self.assertTrue(all(len(row)==1 for row in second))
            self.assertEqual(self.check(second),result)
            self.assertEqual(verify.call_count,2)
            self.assertEqual(len(self.calls),len(first)*2)
        self.extra = True
        delta = self.read()
        self.assertEqual(sum(len(row)==2 for row in delta),7)
        self.assertNotEqual(self.check(delta)["models"],result["models"])

    def test_missing_or_different_reply_cannot_be_reused(self):
        rows = self.read()
        for bad in (rows[1:],rows[:-1],rows+rows[:1],rows[::-1],[[r[0]] for r in rows]):
            self.assertRaises(ValueError,self.check,bad)
        rows[0][1]["block"]["header"]["daaScore"] += 1
        self.assertRaisesRegex(ValueError,"different receipt",self.check,rows)

    def test_failed_reconciliation_requires_new_observation(self):
        self.check(self.read())
        self.spent = False
        with self.assertRaisesRegex(ValueError,"unresolved first submission inputs"):
            self.check(self.read())
        self.spent = True
        with self.assertRaisesRegex(ValueError,"unrecognized receipt"):
            self.check(self.read())

    def test_submission_and_owner_evidence_still_required(self):
        rows = self.read()
        with patch.dict(self.intent["enrollment"],stageId="ba"*64), self.assertRaisesRegex(ValueError,"boundary"):
            self.check(rows)
        with patch.object(consent,"GENESIS_BINDINGS","be"*32), self.assertRaisesRegex(ValueError,"owner"):
            self.check(rows)
        with patch.dict(self.intent,child="bc"*64), self.assertRaisesRegex(ValueError,"lineage"):
            self.check(rows)

    def test_four_distinct_observations_and_no_mixing_with_pre_enrollment(self):
        import testnet12_mad2_recheck as rc
        identity = dict(follow.gate.IDENTITY,params="db"*32,schedule="dc"*32)
        cp = dict(self.cp,**identity)
        services = {}
        channels = {}
        source = self

        class Reader:
            commit = "ac"*20

            def __init__(self, unit):
                self.peer = sha256(unit.encode()).hexdigest()
                cfg = rc.config(self.peer,rc.PORTS[unit],identity,source.stage,source.models,registered=True)
                self.policy = rc.digest(cfg)
                self.capture = op.Capture(source)
                self.replay = op.Replay()
                self.unit = unit

            def read(self, action, block=None):
                node = dict(identity,peer=self.unit,importEpoch=0)
                if action == "scan":
                    return dict(block=cp["block"],daa=cp["daa"],virtual=32001,parents=[cp["block"]])
                source.assertEqual(block,cp["block"])
                if action == "open":
                    return node,cp
                if action == "confirm":
                    return dict(node,sink=block,selectedDaa=cp["daa"],virtualDaa=32001)
                source.assertEqual(action,"receipts")
                return dict(block=block,virtual=32001,epoch=0,peer=self.peer,
                            rows=self.capture.read(cp,32001,source.models,source.stage))

        for unit in rc.PORTS:
            services[unit] = dict(service=dict(peer=unit,importEpoch=0))
            channels[unit] = Reader(unit)
        args = (channels,identity,self.stage,self.models,services)
        for _ in range(2):
            result = rc.collect(*args,submission=self.intent)
            self.assertEqual(result["matchingPeers"],4)
            self.assertEqual(result["history"]["pair"]["submission"]["intentSha256"],self.intent["sha256"])
        with self.assertRaisesRegex(ValueError,"policy"):
            rc.collect(*args)
        with patch.object(channels[unit],"commit","bd"*20), self.assertRaisesRegex(ValueError,"four"):
            rc.collect(*args,submission=self.intent)
