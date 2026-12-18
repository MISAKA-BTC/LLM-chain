"""Read the actual fee, template and issuer contracts against isolated RPC fixtures."""
from copy import deepcopy
from hashlib import sha256
from unittest import TestCase
from unittest.mock import Mock, patch

import smol_admission_carriers as carriers
import test_testnet12_mad2_dispatch as dispatch
import test_testnet12_mad2_fee_probe as fees
import test_testnet12_mad2_tip as tip
import testnet12_mad2_inputs as op
import testnet12_mad2_recheck_worker as worker


class Inputs(TestCase):
    def setUp(self):
        f = fees.FeeObservation()
        f.setUp()
        f.bound()
        self.f = f
        t = self.t = tip.TestMad2Tip()
        t.setUp()
        self.cp = dict(t.point, parentDaa=31199)
        self.who = dict(op.gate.IDENTITY, peer="issuer", importEpoch=0)
        self.status = dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="legacy-stable",
                           importSessionEpoch=0, importSessionPoint=None, consensusParamsId=self.who["params"],
                           consensusScheduleId=self.who["schedule"], genesisHash=self.who["genesis"])
        self.dag = dict(network="testnet-12", sink=self.cp["block"], virtualDaaScore=31201,
                        virtualParentHashes=t.cut["parents"])
        self.enterContext(patch.object(op, "FEE_INPUTS", sha256(op.canonical(f.index)).hexdigest()))
        self.scans = 0
        self.body = [dict(version=0, inputs=[], outputs=[], lockTime=0, subnetworkId=op.room.COINBASE,
                          gas=0, payload=b"not exported".hex(), mass=0)]

    def call(self, method, args=None):
        if method == "getInfo":
            return dict(isSynced=True,p2pId=self.who["peer"])
        if method == "getPalwNodeStatus":
            return deepcopy(self.status)
        if method == "getServerInfo":
            return dict(isSynced=True)
        if method == "getBlockDagInfo":
            return deepcopy(self.dag)
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=args["hash"],daaScore=31199,
                                               palwStateRoot=self.cp["palwCommitment"]),
                                   verboseData=dict(selectedParentHash=self.cp["parent"])))
        if method == "getPalwAcceptanceReads":
            coins = {v["outpoint"]:v for v in self.f.coins}
            return dict(available=True,reserveBalances=[],sink=self.cp["block"],virtualDaa=31201,
                        outpoints=deepcopy([coins[k] for k in args["outpoints"]]))
        if method == "getUtxosByAddresses":
            self.scans += 1
            def row(point, entry):
                tx, i = point.split(":")
                return dict(outpoint=dict(transactionId=tx,index=int(i)),utxoEntry=deepcopy(entry))
            return dict(entries=[row(k,v) for k,v in self.f.index.items()] + [row("ef"*64+":0",{})])
        if method == "getStakeBond":
            return dict(available=False)
        if method == "getMempoolEntriesByAddresses":
            return dict(entries=[])
        if method == "getPalwProducerFacts":
            return dict(classId=carriers.CLASS, available=True, bondKnown=True, lockedBondOutpoints=[carriers.REGISTRANT_BOND],
                        chainPoint=self.cp["block"], daaScore=31201)
        if method == "getPalwFenceSchedule":
            return self.t.reply()
        if method == "getBlockTemplate":
            header = deepcopy(self.t.header)
            header["hashMerkleRoot"] = op.room.root(
                [bytes.fromhex(op.room.transaction_hash(tx)) for tx in self.body], op.room.BODY).hex()
            return dict(isSynced=True, block=dict(header=header, transactions=deepcopy(self.body)))
        self.fail(method)

    def capture(self):
        return op.document(op.canonical(op.capture(self,self.cp,31201,self.who)))

    def replay(self, result):
        return op.replay(result,self.cp,31201,self.who)

    def test_fixed_reads_produce_same_template_and_no_bulk_data(self):
        for i in range(2):
            result = self.capture()
            self.assertEqual(self.scans, i+1)
            raw = op.canonical(result)
            for excluded in (b"not exported".hex().encode(), b"ef"*64, b"getUtxosByAddresses", b"transactions"):
                self.assertNotIn(excluded,raw)
            self.assertEqual(self.replay(result), op.template(self,self.cp,31201,0))
            self.assertEqual(self.scans, i+1)

    def test_reordered_truncated_appended_or_different_arguments(self):
        r = self.capture()
        rows = r["rows"]
        for bad in (rows[::-1],rows[:-1],rows+[None],[["getInfo",{},rows[0][2]]]+rows[1:]):
            self.assertRaises(ValueError,self.replay,dict(r,rows=bad))
        self.assertRaises(ValueError,self.replay,dict(r,virtual=31201.0))
        self.assertRaises(ValueError,self.replay,dict(r,checkpoint=dict(self.cp,parentDaa=31200)))
        self.assertRaises(ValueError,self.replay,dict(r,rows=[["x"*op.LIMIT]]))

    def test_changed_coin_locks_template_or_identity(self):
        r = self.capture()
        def reply(method):
            return next(row[2] for row in r["rows"] if row[0]==method)
        for target,bad in (
                (reply("getPalwNodeStatus"),dict(importSessionEpoch=1)),
                (reply("getInfo"),dict(p2pId="other")),
                (reply("getBlockTemplate")["block"]["header"],dict(daaScore=31200)),
                (reply("getPalwProducerFacts"),dict(lockedBondOutpoints=list(self.f.index)+[carriers.REGISTRANT_BOND])),
                (reply("getStakeBond"),dict(available=True)),
                (reply("project")["entries"][0]["utxoEntry"],dict(amount=1)),
                (reply("getPalwAcceptanceReads")["outpoints"][0],dict(present=True))):
            with patch.dict(target,bad), self.assertRaises(ValueError):
                self.replay(r)

    def test_one_consumption_only_at_issuer(self):
        for unit,port in worker.PORTS.items():
            reader = worker.Reader(self,dict(port=port,identity=op.gate.IDENTITY,models=[],stage=None,registered=False,
                                            peer=sha256(b"issuer").hexdigest()))
            reader.confirmed=(dict(self.who,virtualDaa=31201),self.cp)
            if unit == worker.IBM:
                self.replay(reader.read("inputs",self.cp["block"]))
            self.assertRaises(ValueError,reader.read,"inputs",self.cp["block"])
        self.assertEqual(self.scans,1)

    def test_changed_body_cannot_pass_direct_check_even_at_same_header_clock(self):
        from test_testnet12_mad2_room import payment
        self.body.append(payment())
        ch = Mock()
        ch.read.return_value = self.capture()
        self.body[-1]["inputs"][0]["signatureScript"] = "22"*7226
        self.assertRaisesRegex(ValueError, "changed issuer", op.confirm, ch, self, self.cp, 31201, self.who)
        row, = [r for r in ch.read.return_value["rows"] if r[0] == "getBlockTemplate"]
        row[2]["block"]["heartbeat"]["combinedMass"][1] = 500001
        self.assertRaisesRegex(ValueError, "projected heartbeat Mass", self.replay, ch.read.return_value)

    def test_no_ordinary_template_projection_when_competing(self):
        from test_testnet12_mad2_room import payment
        self.body.append(payment(subnet=op.room.LIFECYCLE))
        self.assertRaisesRegex(ValueError, "specialized", self.capture)

    def test_direct_check_after_replay(self):
        ch = Mock()
        ch.read.return_value = self.capture()
        def confirm():
            return op.confirm(ch,self,self.cp,31201,self.who)
        self.assertEqual(confirm(),op.template(self,self.cp,31201,0))
        ch.read.assert_called_once_with("inputs",self.cp["block"])
        with patch.dict(self.dag,virtualDaaScore=31202), self.assertRaises(ValueError):
            confirm()
        with patch.dict(self.status,importSessionEpoch=2,importSessionPhase="idle"), self.assertRaises(ValueError):
            confirm()

    def test_enroll_stops_before_owner_or_issuance_on_input_failure(self):
        f = dispatch.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.fresh()
        for side in ("before", "after"):
            f.live[side]["checkpoint"].update({k:f.expected[k] for k in op.gate.IDENTITY})
        ch = Mock()
        ch.read.side_effect = TimeoutError()
        with self.assertRaises(TimeoutError):
            dispatch.enroll.enroll(f.db,f.stage,peer=f.rpc,seats={},observe=lambda:f.live,
                                   invoke=f.route,install=f.invoke,inputs_channel=ch)
        ch.read.assert_called_once_with("inputs",f.tip)
        self.assertFalse(f.requests or f.calls)
        f.preflight.assert_not_called()

    def test_preflight_at_original_reservation_precedes_all_ten_actions(self):
        f = dispatch.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.fresh()
        ch = Mock()
        def verify(channel, peer, cp, clock, service):
            self.assertIs(channel,ch)
            self.assertIs(peer,f.rpc)
            self.assertEqual(cp,f.cp)
            self.assertEqual(clock,f.live["before"]["nodes"][0]["virtualDaa"])
            self.assertEqual(service,f.expected["service"])
            self.assertFalse(f.requests or f.calls)
            return f.template.return_value
        with patch.object(op,"confirm",side_effect=verify) as checked:
            result = dispatch.enroll.enroll(f.db,f.stage,peer=f.rpc,seats={},observe=lambda:f.live,
                                            invoke=f.route,install=f.invoke,inputs_channel=ch)
        checked.assert_called_once()
        self.assertEqual((len(f.requests),len(f.calls)),(9,1))
        self.assertTrue(result["inboxInstalled"])
        f.preflight.assert_not_called()
