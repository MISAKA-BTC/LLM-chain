"""Read-only pre-vote simulations with independently pinned T12 views."""
from copy import deepcopy
import json
from unittest import TestCase

import test_testnet12_first_exec as fx
from testnet12_first_exec_preflight import diagnose, observe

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
                doc["model"].update(self.proposals.get(params["key"], {}))
                return dict(available=True, found=True, nowDaa=34241, viewJson=json.dumps(doc))
        reply = super().call(method, params)
        if method == "getBlockDagInfo" and getattr(self, "extra_parent", False):
            reply["virtualParentHashes"].append("79"*64)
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
        self.proposals = {}
        for client in self.clients:
            client.committee = self.committee
            client.proposals = self.proposals

    def read(self, *models):
        return observe(self.clients, [r.pin for r in self.clients], list(models or [fx.MODEL]))

    def plan(self, model, funded, deadline=34260, approved=False):
        anchor = ("a1" if model == fx.MODEL else "a2")*64
        self.f.pool["planned"].append(dict(model=model, anchor=anchor, deadlineExclusiveDaa=deadline, fundedSompi=funded))
        state = "BFT_APPROVED" if approved else "VOTING" if deadline > 34241 else "EXPIRED_UNDECIDED"
        block = "72"*64 if approved else None
        self.proposals[model] = dict(
            latestProposal=dict(anchor=anchor, deadlineExclusive=deadline, generation=1, state=state, decisionBlock=block),
            pendingAdmissionOpening=dict(generation=1) if state == "VOTING" else None,
            latestDecision=dict(yes=True, anchor=anchor, block=block, opening=dict(generation=1)) if approved else None)

    def test_plans_are_model_bound_and_shared_standby_is_counted_once(self):
        self.plan(fx.MODEL, fx.EXEC_PRICE-5)
        self.plan(OTHER, fx.EXEC_PRICE-4, approved=True)
        self.f.pool["standbySompi"] = 6
        result = self.read(OTHER, fx.MODEL)
        self.assertEqual(result["standbyShortfallSompi"], 3)
        for model, state, need in [(fx.MODEL, "pendingProposal", 5), (OTHER, "awaitingRegistration", 4)]:
            row = result["models"][model]
            self.assertEqual((row["state"], row["shortfallBeforeStandbySompi"]), (state, need))
            self.assertIs(row["firstExecBudgetReady"], False)
        single = self.read()
        self.assertEqual(single["competingPlannedModels"], [OTHER])
        self.assertIn("otherPendingProposalsNeedReview", single["blockers"])
        self.assertEqual(single["standbyShortfallSompi"], 0)

    def test_full_plan_cannot_pay_for_another_proposal(self):
        self.plan(OTHER, fx.EXEC_PRICE)
        self.f.pool["standbySompi"] = 0
        self.assertEqual(self.read()["standbyShortfallSompi"], fx.EXEC_PRICE)
        result = self.read(OTHER)
        self.assertEqual(result["standbyShortfallSompi"], 0)
        self.assertIs(result["models"][OTHER]["firstExecBudgetReady"], False)
        self.assertFalse(result["fundsCommitted"] or result["signingAuthorized"])

    def test_full_plan_roster_is_distinct_from_standby_and_epoch_limit(self):
        self.f.pool["planned"] = [dict(model=f"{n:02x}"*64, anchor=f"{n+16:02x}"*64,
                                       deadlineExclusiveDaa=34260, fundedSompi=fx.EXEC_PRICE) for n in range(1, 8)]
        result = self.read()
        self.assertEqual(result["remainingProposalSlots"], 0)
        self.assertEqual(result["standbyShortfallSompi"], 0)
        self.assertEqual(result["blockers"], ["insufficientProposalSlots"])

    def test_original_deadline_also_applies_after_yes_before_registration(self):
        self.plan(fx.MODEL, fx.EXEC_PRICE, deadline=34241)
        self.plan(OTHER, fx.EXEC_PRICE, deadline=34241, approved=True)
        self.f.pool["standbySompi"] = 0
        result = self.read(fx.MODEL, OTHER)
        self.assertEqual(result["standbyShortfallSompi"], 2*fx.EXEC_PRICE)
        self.assertIn("proposalWindowClosed", result["blockers"])

    def test_mad2_anchor_deadline_decision_and_generation_are_bound(self):
        self.plan(fx.MODEL, fx.EXEC_PRICE)
        model = self.proposals[fx.MODEL]
        latest = model["latestProposal"]
        for k, v in (("anchor", "b3"*64), ("deadlineExclusive", 34259), ("state", "REJECTED_BY_VOTE"),
                     ("generation", 2), ("state", "BFT_APPROVED"), ("state", "CONFLICT_HELD")):
            original = latest[k]
            latest[k] = v
            with self.subTest(change=k), self.assertRaises(ValueError):
                self.read()
            latest[k] = original
        self.clients[1].view = deepcopy(self.f.view)
        self.clients[1].view["firstExecPool"]["planned"][0]["fundedSompi"] -= 1
        with self.assertRaisesRegex(ValueError, "different listing"):
            self.read()

    def test_refunds_restore_ordinary_room_without_reopening_epoch_cap(self):
        self.f.pool.update(standbySompi=0, deductedSompi=100, refundedSompi=7*fx.EXEC_PRICE-100)
        self.f.view["epoch"]["accruedSompi"] = 7*fx.EXEC_PRICE
        self.f.pool["ordinaryAccruedSompi"] = 7*fx.EXEC_PRICE-100
        result = self.read()
        self.assertEqual(result["remainingEpochCarveLimitSompi"], 0)
        self.assertIn("batchExceedsRemainingEpochCap", result["blockers"])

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
        self.assertEqual(result["remainingProposalSlots"], 6)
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

    def ordinary(self, accrued, reserved=0):
        self.committee.pop("currentGeneration", None)
        self.committee.update(initialRecovery=dict(state="absent"))
        self.f.view.pop("firstExecPool", None)
        for r in self.clients:
            r.pin.update(fx.RC3)
        model = self.f.model
        model.update(authorized=True, miningAuthorized=True, marketExists=True, effectiveAdmissionYes=True)
        available = max(0, accrued // 9 - reserved)
        model["selectedEpochAllocation"] = dict(epoch=22, epochStartDaa=34240, weight="1",
                                                availableSompi=available, availableBlockUnits=fx.UNIT//9)
        self.f.view["epoch"].update(accruedSompi=accrued, sumA="9")
        self.f.view.update(modelCount=2, models=[
            dict(model=fx.MODEL, epoch=22, capitalSompi="1", weight="1", availableSompi=available,
                 reservedSompi=reserved, cPermille=1000, coefficientSource="commonAdmissionEpoch",
                 availableBlockUnits=2*fx.UNIT//9),
            dict(model=OTHER, epoch=22, capitalSompi="4", weight="8", availableSompi=8*accrued//9,
                 reservedSompi=0, cPermille=1000, coefficientSource="commonAdmissionEpoch",
                 availableBlockUnits=16*fx.UNIT//9)])
        return self.read()

    def test_ordinary_exec_reward_is_independent_of_lead_and_recovery(self):
        target = (fx.EXEC_PRICE + 7) * 9
        for delta in (-1, 0, 1):
            result = self.ordinary(target + delta, 7)
            paid = result["models"][fx.MODEL]["rc3OrdinaryExec"]
            self.assertEqual(paid["requiredBlockUnits"], 0)
            self.assertIs(paid["selectedRewardFits"], delta >= 0)
            self.assertEqual(paid["additionalEpochAccrualSompi"], max(0, -delta))
            self.assertEqual(paid["selectedShortfallSompi"], max(0, -delta))
            self.assertEqual(result["service"]["status"], "initialRecoveryMissing")
            self.assertFalse(result["signingAuthorized"] or result["jobVerified"] or result["fundsCommitted"])

    def test_ordinary_funding_does_not_replace_recovery_or_infer_a_generation(self):
        self.ordinary(9*fx.EXEC_PRICE)
        self.committee.update(initialRecovery=dict(state="authorized", profile="commonBondDuties"))
        result = self.read()
        self.assertEqual(result["service"]["status"], "generationUnavailable")
        self.assertTrue(result["models"][fx.MODEL]["rc3OrdinaryExec"]["selectedRewardFits"])
        self.assertFalse(result["signingAuthorized"] or result["activationAllowed"] or result["admissionAuthorized"])

    def test_ordinary_exec_hidden_reserve_and_overflow(self):
        paid = self.ordinary(8, 7)["models"][fx.MODEL]["rc3OrdinaryExec"]
        self.assertEqual(paid["additionalEpochAccrualSompi"], (fx.EXEC_PRICE + 7)*9 - 8)
        paid = self.ordinary(8, 1 << 62)["models"][fx.MODEL]["rc3OrdinaryExec"]
        self.assertIsNone(paid["additionalEpochAccrualSompi"])
        self.assertEqual(paid["status"], "unreachableAtFixedWeights")

    def test_ordinary_exec_does_not_extrapolate_at_roll_or_on_another_profile(self):
        self.assertNotIn("rc3OrdinaryExec", self.read()["models"][fx.MODEL])
        self.ordinary(fx.EXEC_PRICE * 9)
        v = self.f.view
        v.update(nowDaa=34960, allocationRollPending=True)
        v["fence"].update(allocationEpoch=23)
        for row in v["models"]:
            row["availableBlockUnits"] = None
        cp = dict(self.f.cp, blue=132001, virtualDaa=34960, nowDaa=34960)
        status = dict(self.f.model, modelViewSha256="ab"*32, commonAdmissionActive=True)
        result = diagnose(fx.RC3, fx.RC3, cp, {fx.MODEL: status}, v, self.committee)
        paid = result["models"][fx.MODEL]["rc3OrdinaryExec"]
        self.assertEqual(paid["status"], "epochRollPending")
        for key in ("selectedRewardFits", "selectedShortfallSompi", "additionalEpochAccrualSompi"):
            self.assertIsNone(paid[key])

    def test_missing_joint_ready_needs_a_child_strictly_before_close(self):
        self.window.update(freezeBlue=132002, jointReadyBlock=None)
        self.assertEqual(self.read()["blockers"], ["noJointReadyBeforeExecClose"])
        self.window["freezeBlue"] = 132003
        self.assertEqual(self.read()["blockers"], ["waitingForJointReady"])
        self.window.update(freezeBlue=132002, jointReadyBlock="11"*64)
        self.assertEqual(self.read()["service"]["status"], "jointReadyObserved")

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

    def test_same_sink_and_daa_but_different_virtual_parents(self):
        self.ordinary(fx.EXEC_PRICE*9)
        for client in self.clients[:2]:
            client.extra_parent = True
        with self.assertRaisesRegex(ValueError, "different listing"):
            self.read()
        for client in self.clients[2:]:
            client.extra_parent = True
        result = self.read()
        self.assertEqual(result["matchingPeers"], 4)
        self.assertFalse(result["signingAuthorized"])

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
