"""T12 1.7B allocation and registrant checks, no signatures or transaction submission."""
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_producer as p
from testnet12_first_lead_history import RC3


class Producer(TestCase):
    def setUp(self):
        self.cp = dict(daa=31360, virtualDaa=31360, nowDaa=31361, block="10"*64)
        fence = dict(status="active", fromDaa=18400, allocationFromDaa=18400, allocationEpoch=18)
        self.row = dict(model=p.c.CLASS, epoch=18, capitalSompi="2", weight="2", availableSompi=95, reservedSompi=5,
                        cPermille=1000, coefficientSource="commonAdmissionEpoch", availableBlockUnits=1500000)
        self.view = dict(kind="palwModelAllocation", version=1, engine=True, allocationRollPending=False,
                         tipBlock=self.cp["block"], nowDaa=31361, blockUnitsPerBlock=p.UNIT, fence=fence,
                         truncated=False, modelCount=1, models=[self.row],
                         epoch=dict(index=18, startDaa=31360, sumA="2", accruedSompi=100), nextAllocationEpochDaa=32080)
        self.selected = dict(epoch=18, epochStartDaa=31360, weight="2", availableSompi=95, availableBlockUnits=500000)
        self.model = dict(selectedAllocationEpoch=18, nextAllocationBoundaryDaa=32080,
                          selectedEpochAllocation=self.selected)
        self.used = dict(claims=0, blockUnits=0, rewardSompi=25, roundRights=0, finalWeight="0")
        self.budget = dict(kind="palwBondBudget", version=1, engine=True, bond=p.c.REGISTRANT_BOND, capitalSompi=400,
                           fence=fence, nowDaa=31361, withdrawalHeld=True, caps=dict(self.used, claims=10, rewardSompi=100),
                           window=self.used, openClaims=0, latestReleaseDaa=(1<<64)-1, liabilityHoldUntil=0,
                           openLiabilitySompi="0", openFinalWeight="0")

    def test_after_first_service_term_producer_reports_selected_authorization_and_holds(self):
        # Use an epoch beyond the original committee service interval.
        base = p.START + 32 * p.SPAN
        self.cp.update(daa=base, virtualDaa=base, nowDaa=base+1)
        self.view.update(nowDaa=base+1, nextAllocationEpochDaa=base+p.SPAN)
        self.view["epoch"].update(index=32, startDaa=base)
        self.view["fence"].update(allocationEpoch=32)
        self.budget.update(nowDaa=base+1)
        self.row.update(epoch=32)
        self.selected.update(epoch=32, epochStartDaa=base)
        self.model.update(selectedAllocationEpoch=32, nextAllocationBoundaryDaa=base+p.SPAN,
                          model=p.c.CLASS, activeContainerRegistrantBond=p.c.REGISTRANT_BOND,
                          registeredTirInventoryRoot=p.c.INVENTORY, effectiveAdmissionYes=True,
                          containerBinding=dict(containerRoot=p.c.CONTAINER, boundDaa=31891))
        peer = Mock()
        facts = dict(available=True, bondKnown=True, isBaseClass=False, chainPoint=self.cp["block"],
                     daaScore=base, classId=p.c.CLASS, artifactRoot=p.c.INVENTORY,
                     lockedBondOutpoints=[p.c.REGISTRANT_BOND], bondOperatorId="32"*64,
                     bondCollateral=400, bondProducerFloorShortfall=0, bondCommitted="0", bondClaimExposure="0")
        peer.call.return_value = facts
        views = {("model-allocation", ""): self.view, ("bond-budget", p.c.REGISTRANT_BOND): self.budget}
        who = dict(RC3, peer="peer", importEpoch=1)
        pin = (who, self.cp, ["31"*64])
        with patch.object(p.capital, "_pin", return_value=pin) as pin_check, patch.object(
                p.capital, "registrant_key"), patch.object(
                p.capital, "_view", side_effect=lambda peer, view, key: views[view, key]):
            for authorized, reason in ((True, ""), (True, "bond held"), (False, "model stopped")):
                self.model["miningAuthorized"] = authorized
                facts["notReadyReason"] = reason
                observed = p.sample(peer, self.cp, self.model, 400)
                self.assertIs(observed["miningAuthorized"], authorized)
                self.assertEqual(observed["producerHold"], reason)
                self.assertTrue(observed["room"]["oneLeadBlockFits"])
                self.assertIs(observed["execRewardRoom"]["selectedModelRewardFits"], False)
                self.assertFalse(observed["jobVerified"] or observed["workerVerified"] or observed["signingAuthorized"])
            for wrong in ((dict(who, importEpoch=2), *pin[1:]), (who, self.cp, ["32"*64])):
                with self.assertRaisesRegex(ValueError, "different producer checkpoint"):
                    p.sample(peer, self.cp, self.model, 400, wrong)
            pin_check.side_effect = (pin, (dict(who, importEpoch=2), *pin[1:]))
            with self.assertRaisesRegex(ValueError, "profile or checkpoint changed"):
                p.sample(peer, self.cp, self.model, 400)
        self.assertEqual([call.args[0] for call in peer.call.call_args_list], ["getPalwProducerFacts"]*4)

    def check(self):
        return p.allocation(self.cp, self.model, self.view)

    def test_lead_bound_uses_candidate_reserve_and_does_not_cross_epoch(self):
        self.assertEqual(self.check()["leadRoomLowerBoundDaa"], 31361)
        self.selected.update(availableBlockUnits=0)
        self.row.update(availableBlockUnits=0)
        self.assertEqual(self.check()["leadRoomLowerBoundDaa"], 31362)
        bound = p.lead_room_lower_bound
        self.assertIsNone(bound(31360, 32079, 1, 1, 999999))
        self.assertIsNone(bound(31360, 31361, 0, 1, 0))
        self.assertRaises(ValueError, bound, 31360, 32080, 1, 1, 0)
        self.assertRaises(ValueError, bound, 31360, 31360, 1, 2, 500001)

    def test_lead_bound_with_competing_weight_and_integer_rounding(self):
        n = 154618351126956
        total = 78224032168313952 + n
        first = p.lead_room_lower_bound(33520, 33520, n, total, p.share(p.UNIT, n, total))
        self.assertEqual(first, 34026)
        self.assertLess(p.share((first - 33520) * p.UNIT, n, total), p.UNIT)
        self.assertGreaterEqual(p.share((first - 33519) * p.UNIT, n, total), p.UNIT)

    def test_selected_and_candidate_differ_by_accrual(self):
        self.assertTrue(self.check()["oneLeadBlockFits"])
        for n in (0, 500000, 1499999, 1500001, True):
            with patch.dict(self.row, availableBlockUnits=n):
                self.assertRaises(ValueError, self.check)

    def test_bootstrap_and_no_share_are_distinct(self):
        self.row["model"] = "22"*64
        self.model["selectedEpochAllocation"] = None
        self.assertFalse(self.check()["oneLeadBlockFits"])
        self.view.update(models=[], modelCount=0)
        self.view["epoch"]["sumA"] = "0"
        self.assertEqual(self.check()["mode"], "bootstrap")
        self.assertIsNone(self.check()["oneLeadBlockFits"])
        self.assertIsNone(self.check()["leadRoomLowerBoundDaa"])

    def test_epoch_roll_cannot_carry_previous_room(self):
        self.cp.update(daa=32079, virtualDaa=32079, nowDaa=32080)
        self.view.update(nowDaa=32080, allocationRollPending=True)
        self.view["fence"]["allocationEpoch"] = 19
        self.assertRaises(ValueError, self.check)
        self.row["availableBlockUnits"] = None
        self.assertEqual(self.check()["mode"], "rollPending")
        self.assertIsNone(self.check()["oneLeadBlockFits"])
        self.assertIsNone(self.check()["leadRoomLowerBoundDaa"])

    def test_wrong_profile_roster_and_reward(self):
        for target, change in ((self.view, dict(truncated=True)), (self.view, dict(tipBlock="33"*64)),
                               (self.view, dict(modelCount=2, models=[self.row]*2)),
                               (self.row, dict(cPermille=300)), (self.row, dict(reservedSompi=0)),
                               (self.selected, dict(availableSompi=94)), (self.row, dict(epoch=17)),
                               (self.selected, dict(weight="3")), (self.view["epoch"], dict(sumA="3"))):
            with patch.dict(target, change):
                self.assertRaises(ValueError, self.check)

    def test_unrelated_model_and_epoch_numbers_must_match_the_native_view(self):
        self.view["models"].append(dict(self.row, model="22"*64, availableSompi=45))
        self.view.update(modelCount=2)
        self.view["epoch"].update(sumA="4")
        self.row.update(availableSompi=45, availableBlockUnits=500000)
        self.selected.update(availableSompi=45, availableBlockUnits=0)
        self.assertEqual(self.check()["selectedRewardRoomSompi"], 45)
        for target, change in ((self.view["models"][1], dict(reservedSompi=4)),
                               (self.view["models"][1], dict(availableSompi=46)),
                               (self.view["epoch"], dict(index=18.0)),
                               (self.selected, dict(epoch=18.0))):
            with self.subTest(change=change), patch.dict(target, change):
                self.assertRaises(ValueError, self.check)

    def test_weight_uses_epoch_average_not_only_total(self):
        for capital in ("0", "1", "3", "02", None, 2, str(1 << 128)):
            with patch.dict(self.row, capitalSompi=capital):
                self.assertRaises(ValueError, self.check)
        for capital, expected in (("2880761859", "154618351126956"),
                                  (str(1 << 64), str((1 << 96) - (3 << 31)))):
            self.row.update(capitalSompi=capital, weight=expected)
            self.selected.update(weight=expected)
            self.view["epoch"].update(sumA=expected)
            self.assertTrue(self.check()["oneLeadBlockFits"])

    def test_another_models_inconsistent_weight_invalidates_denominator(self):
        self.row.update(model="22"*64)
        self.model["selectedEpochAllocation"] = None
        for changes in (dict(capitalSompi="0"), dict(coefficientSource="historicalTierView"), dict(cPermille=300)):
            with patch.dict(self.row, changes):
                self.assertRaises(ValueError, self.check)

    def test_separate_reservation_and_block_units(self):
        self.view["epoch"]["sumA"] = "4"
        self.view["models"].append(dict(self.row, model="22"*64, availableSompi=45))
        self.view["modelCount"] = 2
        self.row.update(availableSompi=45, availableBlockUnits=500000)
        self.selected.update(availableSompi=45, availableBlockUnits=0)
        self.assertEqual(self.check()["selectedRewardRoomSompi"], 45)
        self.assertFalse(self.check()["oneLeadBlockFits"])
        self.row.update(availableBlockUnits=500001)
        self.assertRaises(ValueError, self.check)

    def exec_room(self, identity=RC3):
        return p.exec_reward_room(identity, self.check(), self.view)

    def test_exec_room_rounds_down_and_counts_reservations(self):
        required = 444_562_014_000
        self.view["epoch"]["sumA"] = "4"
        self.view["models"].append(dict(self.row, model="22"*64, availableSompi=45))
        self.view["modelCount"] = 2
        self.row.update(availableBlockUnits=500000)
        self.selected.update(availableBlockUnits=0)
        # With half the total weight, one extra gross sompi below the
        # threshold is rounded down. The existing 5-sompi debit still applies.
        for gross, fits in ((2 * (required + 5) - 1, False), (2 * (required + 5), True)):
            self.view["epoch"]["accruedSompi"] = gross
            self.view["models"][1]["availableSompi"] = gross // 2 - 5
            self.row["availableSompi"] = self.selected["availableSompi"] = gross // 2 - 5
            self.assertFalse(self.check()["oneLeadBlockFits"])
            self.assertEqual(self.exec_room(), dict(status="selectedModelReward", requiredSompi=required,
                                                  selectedModelRewardFits=fits))

    def test_exec_room_rejects_unverified_profile_and_stale_model_row(self):
        for identity in ({}, dict(RC3, params="00"*32), dict(RC3, schedule="00"*32),
                         dict(RC3, genesis="00"*64)):
            self.assertEqual(self.exec_room(identity), dict(status="unknownProfile", requiredSompi=None,
                                                           selectedModelRewardFits=None))
        self.row.update(epoch=17)
        self.view["models"].append(dict(self.row, model="22"*64, epoch=18))
        self.view["modelCount"] = 2
        self.model["selectedEpochAllocation"] = None
        with self.assertRaisesRegex(ValueError, "allocation reward room"):
            self.exec_room()
        self.row["availableSompi"] = 0
        self.assertIsNone(self.check()["reservedSompi"])
        result = self.exec_room()
        self.assertEqual(result["status"], "staleModelRow")
        self.assertIsNone(result["selectedModelRewardFits"])

    def test_exec_room_is_unknown_at_epoch_roll_or_bootstrap(self):
        self.cp.update(daa=32079, virtualDaa=32079, nowDaa=32080)
        self.view.update(nowDaa=32080, allocationRollPending=True)
        self.view["fence"]["allocationEpoch"] = 19
        self.row.update(availableBlockUnits=None)
        self.assertEqual(self.exec_room()["status"], "epochRollPending")
        self.assertIsNone(self.exec_room()["selectedModelRewardFits"])
        self.cp.update(daa=31360, virtualDaa=31360, nowDaa=31361)
        self.view.update(nowDaa=31361, allocationRollPending=False, modelCount=0, models=[])
        self.view["fence"]["allocationEpoch"] = 18
        self.view["epoch"]["sumA"] = "0"
        self.model["selectedEpochAllocation"] = None
        self.assertEqual(self.exec_room()["status"], "bootstrap")
        self.assertIsNone(self.exec_room()["selectedModelRewardFits"])

    def test_unknown_payment_boundary_is_not_zero_or_release_date(self):
        w = p.bond_window(self.budget, self.cp, 400)
        self.assertTrue(w["withdrawalHeld"] and w["releaseUnknown"])
        self.assertIsNone(w["latestReleaseDaa"])
        self.assertEqual(w["remaining"]["rewardSompi"], 75)
        for changes in (dict(withdrawalHeld=False), dict(capitalSompi=399), dict(window=None), dict(nowDaa=32080)):
            with patch.dict(self.budget, changes):
                self.assertRaises(ValueError, p.bond_window, self.budget, self.cp, 400)

    def test_open_liability_survives_issuance_window(self):
        self.budget.update(latestReleaseDaa=31361, withdrawalHeld=False)
        self.assertFalse(p.bond_window(self.budget, self.cp, 400)["releaseUnknown"])
        for changes in (dict(openClaims=1), dict(liabilityHoldUntil=31362)):
            with patch.dict(self.budget, changes):
                self.assertRaises(ValueError, p.bond_window, self.budget, self.cp, 400)

    def test_first_lead_does_not_add_to_ordinary_balance(self):
        self.cp.update(daa=33520, virtualDaa=33520, nowDaa=33521)
        self.view.update(nowDaa=33521, nextAllocationEpochDaa=34240)
        self.view["fence"].update(allocationEpoch=21)
        self.view["epoch"].update(index=21, startDaa=33520, accruedSompi=0)
        self.model.update(selectedAllocationEpoch=21, nextAllocationBoundaryDaa=34240)
        self.selected.update(epoch=21, epochStartDaa=33520, availableBlockUnits=0, availableSompi=0)
        self.row.update(epoch=21, availableBlockUnits=0, reservedSompi=0, availableSompi=0)
        self.view["firstLeadPool"] = dict(epoch=21, totalBlockUnits=720*p.UNIT, firstBlockUnits=p.UNIT,
            rewardBasis="actualCarveV2", totalRewardSompi=0, firstRewardSompi=p.FIRST_PRICE, ordinaryAccruedSompi=0)
        grant = dict(firstId="81"*64, ownerEpoch=21, marketPosition=0, rewardSompi=p.FIRST_PRICE,
                     decision="reserved", usable=True, expiresExclusive=34240)
        self.row["firstLead"] = grant
        with self.assertRaises(ValueError):
            self.check()
        with patch.dict(grant, usable=False):
            self.assertFalse(self.check()["firstLeadUsable"])
        self.view["epoch"]["accruedSompi"] = p.FIRST_PRICE
        self.view["firstLeadPool"]["totalRewardSompi"] = p.FIRST_PRICE
        result = self.check()
        self.assertTrue(result["firstLeadUsable"] and result["oneLeadBlockFits"])
        self.assertEqual(result["leadRoomLowerBoundDaa"], 33521)
        self.assertEqual(result["candidateBlockUnits"], 0)
        self.assertEqual(self.exec_room()["status"], "inconsistentProfile")
        self.assertIsNone(self.exec_room()["selectedModelRewardFits"])
        with patch.dict(grant, decision="assigned", usable=False):
            self.assertFalse(self.check()["oneLeadBlockFits"])
        for wrong in [dict(ownerEpoch=20), dict(usable=False), dict(rewardSompi=1), dict(expiresExclusive=34241)]:
            with patch.dict(grant, **wrong), self.assertRaises(ValueError):
                self.check()
        with patch.dict(self.view["firstLeadPool"], firstBlockUnits=0), self.assertRaises(ValueError):
            self.check()
        gross = 274_952_714_418_720  # Public epoch 20, selected DAA 33,229.
        normal = gross - p.FIRST_PRICE
        self.view["epoch"]["accruedSompi"] = gross
        pool = self.view["firstLeadPool"]
        pool.update(totalRewardSompi=gross, ordinaryAccruedSompi=normal)
        self.row["availableSompi"] = self.selected["availableSompi"] = normal
        self.assertEqual(self.check()["selectedRewardRoomSompi"], normal)
        with patch.dict(pool, ordinaryAccruedSompi=719*p.FIRST_PRICE), self.assertRaises(ValueError):
            self.check()
