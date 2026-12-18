"""Capital diagnostics do not sign, fund, or imply a live assignment."""
from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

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
