"""Read-only pre-vote simulations with independently pinned T12 views."""
from copy import deepcopy
import json
from unittest import TestCase

import test_testnet12_first_exec as fx
from testnet12_first_exec_preflight import observe

OTHER = "84"*64


class Reader(fx.Reader):
    def call(self, method, params=None):
        if method == "getPalwFenceSchedule":
            if params["view"] == "tb1-committee":
                doc = self.committee
                return dict(available=True, found=True, nowDaa=doc["nowDaa"], viewJson=json.dumps(doc))
            if params["view"] == "mad2-admission":
                doc = deepcopy(self.status)
                doc["model"]["model"] = params["key"]
                return dict(available=True, found=True, nowDaa=34241, viewJson=json.dumps(doc))
        reply = super().call(method, params)
        if method == "getBlockDagInfo" and self.reads > 1 and getattr(self, "move", False):
            reply["virtualDaaScore"] += 2
        return reply


class Listing(TestCase):
    def setUp(self):
        self.f = f = fx.FirstExec()
        f.setUp()
        f.model.update(authorized=False, miningAuthorized=False, marketExists=False, effectiveAdmissionYes=None)
        f.pool.update(count=0, models=[], standbySompi=fx.EXEC_PRICE)
        self.window = dict(freezeBlue=132005, releaseFromDaa=34243, jointReadyBlock="11"*64)
        self.generation = dict(assignment="13"*64, generation=1, keysRegistered=4, signingAuthorized=False,
                               stage="AwaitingRoleFreeze", execWindow=self.window)
        self.committee = dict(kind="palwTb1Committee", version=1, network="testnet-12", selectedTip=fx.BLOCK,
                              nowDaa=34240, selectedTipBlueScore=132001, currentGeneration=self.generation,
                              initialRecovery=dict(state="authorized", profile="commonBondDuties"))
        self.clients = [Reader(i, f.view, f.status) for i in range(4)]
        for client in self.clients:
            client.committee = self.committee

    def read(self, *models):
        return observe(self.clients, [r.pin for r in self.clients], list(models or [fx.MODEL]))

    def test_funded_pre_vote_never_gives_authority(self):
        result = self.read()
        self.assertEqual(result["blockers"], [])
        self.assertEqual(result["standbyShortfallSompi"], 0)
        self.assertTrue(result["diagnosticOnly"])
        for flag in ("signingAuthorized", "activationAllowed", "admissionAuthorized", "fundsCommitted", "jobVerified"):
            self.assertIs(result[flag], False)

    def test_two_openings_compete_only_for_worker_capital(self):
        result = self.read(OTHER, fx.MODEL)
        self.assertEqual(result["prospectiveModels"], [fx.MODEL, OTHER])
        self.assertEqual(result["standbyShortfallSompi"], fx.EXEC_PRICE)
        self.assertEqual(result["blockers"], ["insufficientStandby"])
        self.f.pool["standbySompi"] -= 1
        self.assertEqual(self.read()["standbyShortfallSompi"], 1)

    def test_previous_queue_and_unavailable_service(self):
        self.f.pool.update(count=1, models=[dict(self.f.grant, model=OTHER, status="waitingForJointReady",
                                                 expiresExclusiveEpoch=None, budgetReady=False)], standbySompi=0)
        self.window["jointReadyBlock"] = None
        result = self.read()
        self.assertEqual(result["earlierModels"], [OTHER])
        self.assertIn("earlierReservationsNeedReview", result["blockers"])
        self.assertIn("waitingForJointReady", result["blockers"])

    def test_epoch_ceiling_is_not_available_cash(self):
        f = self.f
        f.pool.update(deductedSompi=7*fx.EXEC_PRICE, standbySompi=0)
        f.view["epoch"].update(accruedSompi=7*fx.EXEC_PRICE+100)
        result = self.read()
        self.assertEqual(result["remainingEpochCarveLimitSompi"], 0)
        self.assertIn("batchExceedsRemainingEpochCap", result["blockers"])
        f.pool["standbySompi"] = fx.EXEC_PRICE
        self.assertEqual(self.read()["blockers"], [])

    def test_not_a_second_grant(self):
        for change in (dict(marketExists=True), dict(effectiveAdmissionYes=False), dict(stopped=True)):
            self.f.model.update(marketExists=False, effectiveAdmissionYes=None, stopped=False)
            self.f.model.update(change)
            self.assertIn("noNewOpening", self.read()["blockers"])
        self.f.pool.update(count=1, models=[dict(self.f.grant, status="used", expiresExclusiveEpoch=None,
                                                rewardSompi=None, fundedSompi=None, budgetReady=False)])
        self.assertEqual(self.read()["models"][fx.MODEL]["state"], "used")

    def test_old_rc3_peer_has_no_generation_or_exec_overlay(self):
        del self.committee["currentGeneration"], self.f.view["firstExecPool"]
        self.committee.update(initialRecovery=dict(state="absent"))
        for r in self.clients:
            r.pin.update(fx.RC3)
        result = self.read()
        self.assertEqual(result["blockers"], ["initialRecoveryMissing", "firstExecNotActive"])
        self.assertIsNone(result["standbyShortfallSompi"])

    def test_blue_or_daa_closes_independently(self):
        self.window["freezeBlue"] = 132001
        self.assertIn("execWindowClosed", self.read()["blockers"])
        self.window.update(freezeBlue=132005, releaseFromDaa=34241)
        self.assertIn("execWindowClosed", self.read()["blockers"])
        self.window["releaseFromDaa"] = 34243
        self.generation["keysRegistered"] = 3
        self.assertIn("dutyKeysMissing", self.read()["blockers"])
        del self.generation["execWindow"]
        self.assertIn("windowUnavailable", self.read()["blockers"])

    def test_different_observations_or_moving_tip(self):
        self.clients[-1].committee = dict(self.committee, currentGeneration=None)
        with self.assertRaisesRegex(ValueError, "different listing"):
            self.read()
        self.clients[-1].committee = self.committee
        self.clients[-1].move = True
        self.clients[-1].reads = 0
        with self.assertRaisesRegex(ValueError, "tip, parents or import"):
            self.read()

    def test_actual_open_after_skipped_boundary(self):
        f = self.f
        f.cp.update(daa=34245, virtualDaa=34245, nowDaa=34246)
        f.view.update(nowDaa=34246)
        f.view["epoch"].update(startDaa=34245, sumA="1")
        f.model["selectedEpochAllocation"] = dict(epoch=22, epochStartDaa=34245, weight="1",
                                                 availableSompi=100, availableBlockUnits=fx.UNIT)
        row = dict(model=fx.MODEL, epoch=22, weight="1", capitalSompi="1", reservedSompi=0, availableSompi=100,
                   availableBlockUnits=2*fx.UNIT, cPermille=1000, coefficientSource="commonAdmissionEpoch")
        f.view.update(modelCount=1, models=[row])
        self.assertEqual(f.check()["candidateBlockUnits"], 2*fx.UNIT)
        f.view["nextAllocationEpochDaa"] += 5
        with self.assertRaises(ValueError):
            f.check()
        f.view["nextAllocationEpochDaa"] -= 5
        for wrong in (34239, 34240, 34246):
            f.view["epoch"]["startDaa"] = wrong
            with self.assertRaises(ValueError):
                f.check()
