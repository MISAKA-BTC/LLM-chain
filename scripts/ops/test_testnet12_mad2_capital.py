"""Capital diagnostics do not sign, fund, or imply a live assignment."""
from copy import deepcopy
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_capital as cap


class Capital(TestCase):
    def setUp(self):
        self.quote = dict(cap.gate.IDENTITY, inputSompi=2776218151, unsignedOnly=True, blockMassLimit=500000,
                          assignment=dict(bytes=4786, computeMass=22987, transientMass=49108, storageMass=0,
                                          minimumChangeSompi=221910, minimumRelaySompi=229870, feeSompi=287337,
                                          nonDustChange=True, positiveChange=True))
        self.cp = dict(parent="24"*64, block="11"*64, daa=32000, virtualDaa=32001)
        self.model = dict(miningAuthorized=True, marketExists=True,
                          marketMigrationPending=False, marketMigrationWaitingClaim=None, effectiveAdmissionYes=True, stopped=False,
                          burnPaused=False, effectiveAdmissionOpening=dict(descriptor="13"*64),
                          effectiveAdmissionBlock="17"*64, effectiveAdmissionMarker="18"*64)
        self.live = dict(matchedServices=4, before=dict(checkpoint=dict(self.cp, **cap.gate.IDENTITY),
                         nodes=[dict(peer=i, importEpoch=3) for i in range(4)]), models={}, history={}, serviceObservations={})
        self.counter = 0

    def observe(self):
        self.counter += 1
        report = deepcopy(self.live)
        report["before"]["observedAt"] = self.counter
        return report

    def sample(self, peer, profile):
        return dict(peer=peer, importEpoch=3), dict(cp=self.cp, ownerPublic="77"*2592, assignment=dict(fence=dict(allocationEpoch=18)),
            admission=dict(authorityEnrolled=True, model=self.model), collateral=93906221001040, feeInput=dict(amount=2776218151))

    def decide(self, args, peers, *, observe):
        observe()
        return dict(matchingPeers=4, candidateMiningAuthorized=True, selectedTip=self.cp["block"],
                    descriptor="13"*64, modelViewSha256=cap.model_digest(self.model),
                    decisionBlock="17"*64, decisionMarker="18"*64)

    def test_spend_conflict_during_admission_read_at_same_tip(self):
        peer = Mock()
        term = cap.terms()
        key, bond = term["input"], term["registrantBond"]
        cp = dict(self.cp, nowDaa=32001)
        self.enterContext(patch.object(cap, "_pin", return_value=({}, cp, [])))
        self.enterContext(patch.object(cap, "registrant_key", return_value="77"*2592))
        self.enterContext(patch.object(cap.c, "block", return_value=dict(
            header=dict(hash=cp["parent"], daaScore=31999), verboseData=dict(isChainBlock=True))))
        fee = dict(outpoint=key, present=True, amount=term["inputSompi"], scriptVersion=0, scriptHex=cap.c.SCRIPT[4:])
        owner = dict(outpoint=bond, present=True, amount=term["assignmentSompi"])

        def read(method, args):
            if method == "getPalwAcceptanceReads":
                return dict(available=True, sink=cp["block"], virtualDaa=32001, reserveBalances=[], outpoints=[fee, owner])
            self.assertEqual(method, "getPalwProducerFacts")
            return dict(available=True, bondKnown=True, classId=cap.c.CLASS, chainPoint=cp["block"],
                        daaScore=32001, bondCollateral=owner["amount"])

        peer.call.side_effect = read
        assignment = dict(tipBlock=cp["block"], nowDaa=32001, bondActive=True, bond=bond, assigned=False,
                          pending=None, effective=None, sequence=None, pendingSinceEpoch=None, pendingPromotionEpoch=None,
                          pendingPromotionDaa=None, fence=dict(status="active", allocationEpoch=18))
        model = dict(self.model, model=cap.c.CLASS, activeContainerRegistrantBond=bond,
                     registeredTirInventoryRoot=cap.c.INVENTORY, containerBinding=dict(containerRoot=cap.c.CONTAINER, boundDaa=31891))
        admission = dict(selectedBlock=cp["block"], selectedDaa=32000, nowDaa=32001, model=model)
        views = self.enterContext(patch.object(cap, "_view", side_effect=[assignment, admission]))
        coin = dict(amount=fee["amount"], scriptPublicKey=cap.c.SCRIPT, blockDaaScore=term["confirmedDaa"], isCoinbase=False)

        def spendable(*args, **kwargs):
            if views.call_count == 2:
                raise ValueError("approved fee input already pending")
            return {key: coin}

        with patch.object(cap.c, "spendable", side_effect=spendable):
            self.assertRaisesRegex(ValueError, "already pending", cap.sample, peer, cap.gate.IDENTITY, raw=cap.TERMS.read_bytes())

        views.side_effect = [assignment, admission]
        with patch.object(cap.c, "spendable", side_effect=[{key: coin}, {key: dict(coin, amount=1)}]):
            self.assertRaisesRegex(ValueError, "funding changed", cap.sample, peer, cap.gate.IDENTITY, raw=cap.TERMS.read_bytes())
        views.side_effect = [assignment, admission]
        with patch.object(cap.c, "spendable", return_value={key: coin}):
            _, row = cap.sample(peer, cap.gate.IDENTITY, raw=cap.TERMS.read_bytes())
            self.assertEqual(row["feeInput"], coin)

    def test_unsigned_size_and_input_limits(self):
        self.assertEqual(cap.check_quote(self.quote, cap.gate.IDENTITY), 287337)
        for field, bad in (("feeSompi",287338), ("bytes",4785), ("storageMass",480001),
                           ("positiveChange",1), ("minimumChangeSompi",0), ("transientMass",True)):
            with patch.dict(self.quote["assignment"], {field:bad}):
                self.assertRaises(ValueError, cap.check_quote, self.quote, cap.gate.IDENTITY)
        for field, bad in (("unsignedOnly",False), ("params","13"*32), ("inputSompi",2776218150)):
            self.assertRaises(ValueError, cap.check_quote, dict(self.quote, **{field:bad}), cap.gate.IDENTITY)

    def test_three_peers_are_diagnostic_only(self):
        with patch.object(cap, "sample", self.sample):
            result = cap.collect(range(3), self.quote)
            self.assertFalse(result["decisionVerified"] or result["signingAuthorized"] or result["submitted"])
            self.assertEqual(result["changeSompi"], 2775930814)
            self.assertRaises(ValueError, cap.collect, [1,1,2], self.quote)

    def test_bracket_requires_final_observation_and_stable_history(self):
        def decide(args, peers, *, observe):
            result = self.decide(args, peers, observe=observe)
            observe()
            return result

        def review(read):
            return cap.collect(range(4), self.quote, args=object(), observe=read, bracket=True)

        with patch.object(cap, "sample", self.sample), patch.object(cap, "decision", decide):
            self.assertTrue(review(self.observe)["decisionVerified"])
            self.assertEqual(self.counter, 2)
            changed = dict(self.observe(), history={"other": 1})
            self.assertRaisesRegex(ValueError, "review moved", review, iter([self.observe(), changed]).__next__)
        with patch.object(cap, "decision", self.decide):
            self.assertRaisesRegex(ValueError, "missing final", review, self.observe)

    def test_assignment_requires_current_yes_and_market(self):
        with patch.object(cap, "sample", self.sample), patch.object(cap, "decision", self.decide):
            def collect():
                return cap.collect(range(4), self.quote, args=object(), observe=self.observe)
            self.assertTrue(collect()["decisionVerified"])
            for key, value in (("marketExists",False), ("marketMigrationPending",True),
                               ("marketMigrationPending",0), ("marketMigrationWaitingClaim","12"*64),
                               ("effectiveAdmissionYes",False), ("burnPaused",True),
                               ("stopped",True), ("effectiveAdmissionMarker","55"*64), ("effectiveAdmissionBlock","60"*64)):
                with patch.dict(self.model, {key:value}):
                    self.assertRaises(ValueError, collect)

    def test_timestamp_can_change_but_not_generation_or_tip(self):
        with patch.object(cap, "sample", self.sample), patch.object(cap, "decision", self.decide):
            self.assertTrue(cap.collect(range(4), self.quote, args=object(), observe=self.observe)["decisionVerified"])
            for field, value in (("serviceObservations",{"different":1}), ("history",{"other":1})):
                reports = [self.observe(), self.observe(), dict(self.observe(), **{field:value})]
                self.assertRaisesRegex(ValueError, "review moved", cap.collect, range(4), self.quote,
                                       args=object(), observe=iter(reports).__next__)
            self.live["before"]["nodes"][1]["importEpoch"] = 2
            self.assertRaises(ValueError, cap.collect, range(4), self.quote, args=object(), observe=self.observe)
