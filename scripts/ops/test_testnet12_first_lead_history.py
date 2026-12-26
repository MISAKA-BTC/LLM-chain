"""Read-only RC3 checks. No synthetic view may authorize a late grant."""
from copy import deepcopy
from math import isqrt
from unittest import TestCase

import testnet12_first_lead_history as history
import test_testnet12_first_lead as census


class History(TestCase):
    def setUp(self):
        fixture = census.Census()
        fixture.setUp()
        self.old = fixture.snapshot
        self.roster = [r["classId"] for r in history.document(history.REFERENCE.read_bytes())["classes"]]
        self.roster.remove(history.CLASS)
        self.roster.insert(0, history.CLASS)
        self.old["models"] = {
            m: dict(authorized=True, miningAuthorized=True, stopped=False, burnPaused=False,
                    marketExists=True, marketMigrationPending=False, marketMigrationWaitingClaim=None,
                    effectiveAdmissionYes=True if i == 0 else None, selectedEpochAllocation=None,
                    selectedAllocationEpoch=20, nextAllocationBoundaryDaa=33520, nowDaa=33100,
                    commonAdmissionActive=True) for i, m in enumerate(self.roster)}
        self.old["opening"] = [dict(self.old["opening"][1], model=history.CLASS, daa=32506)]
        self.old["allocation"].update(bond=history.REGISTRANT_BOND, kind="palwCapitalAssignment",
            version=1, fence=self.old["budget"]["fence"], nowDaa=33100,
            pending=[dict(model=history.CLASS, amountSompi=20_165_333_013)])

    @staticmethod
    def fleet(s):
        return [(dict(history.RC3, peer=str(i), importEpoch=0), deepcopy(s)) for i in range(4)]

    def promoted(self, capitals=(2_880_761_859, 320_084_650_080), daa=33520):
        s = deepcopy(self.old)
        b, a = s["budget"], s["allocation"]
        block = "bb"*64
        rolling = daa == 34239
        s["point"].update(block=block, daa=daa, blue=133500, nowDaa=daa+1, virtualDaa=daa)
        a.update(tipBlock=block, nowDaa=daa+1, effective=a["pending"], pending=None,
                 pendingPromotionDaa=None, pendingPromotionEpoch=None)
        weights = [isqrt(n**3) for n in capitals]
        total = sum(weights)
        b["fence"]["allocationEpoch"] = 22 if rolling else 21
        b["epoch"].update(index=21, startDaa=33520, sumA=str(total), accruedSompi=10**12)
        b.update(tipBlock=block, nowDaa=daa+1, nextAllocationEpochDaa=34240,
                 allocationRollPending=rolling, modelCount=len(weights), models=[])
        for m in s["models"].values():
            m.update(selectedAllocationEpoch=21, nextAllocationBoundaryDaa=34240, nowDaa=daa+1)
        for m, cap, w in zip(self.roster, capitals, weights):
            reward = 10**12 * w // total
            selected = (daa-33519) * 10**6 * w // total
            prospective = None if rolling else (daa-33518) * 10**6 * w // total
            b["models"].append(dict(model=m, epoch=21, weight=str(w), capitalSompi=str(cap),
                reservedSompi=0, availableSompi=reward, availableBlockUnits=prospective,
                cPermille=1000, coefficientSource="commonAdmissionEpoch"))
            s["models"][m]["selectedEpochAllocation"] = dict(
                epoch=21, epochStartDaa=33520, weight=str(w), availableSompi=reward,
                availableBlockUnits=selected)
        return s

    def audit(self, after):
        return history.audit_history(self.fleet(self.old), self.fleet(after))

    def test_new_census_after_restart_is_evidence_only_and_keeps_all_four_identities(self):
        from testnet12_first_lead import candidate
        for daa in (33420, 33501):
            snapshot = deepcopy(self.old)
            snapshot["point"].update(daa=daa, nowDaa=daa+1, virtualDaa=daa)
            for view in [snapshot["allocation"], snapshot["budget"], *snapshot["models"].values()]:
                view["nowDaa"] = daa+1
            before = self.fleet(snapshot)
            after = self.fleet(self.promoted())
            before[2][0]["peer"] = "after-restart"
            with self.assertRaisesRegex(ValueError, "peer"):
                history.audit_history(before, after)
            after[2][0]["peer"] = "after-restart"
            report = history.audit_history(before, after)
            self.assertEqual(report["beforeDaa"], daa)
            self.assertFalse(report["migrationAuthorized"] or report["signingAuthorized"])
            with self.assertRaisesRegex(ValueError, "no normal Fence"):
                candidate(before, self.roster, history.RC3)

    def test_before_only_reports_uncovered_bootstrap_and_no_forecast(self):
        before = self.fleet(self.old)
        saved = deepcopy(before)
        result = history.audit_history(before)
        self.assertEqual(saved, before)
        self.assertIsNone(result["legacyRoll"])
        model = result["models"][0]
        self.assertIsNone(model["epoch20GrossBlockUnits"])
        self.assertIn("epoch19BootstrapAcceptanceHistory", model["missingEvidence"])
        self.assertIn("epoch20Bootstrap", model["missingEvidence"])
        self.assertIn("legacyEpoch21Roll", model["missingEvidence"])
        self.assertNotIn("activation_daa", result)

    def test_funded_epoch20_distinguishes_zero_weight_from_bootstrap(self):
        other = self.roster[1]
        self.old["budget"]["epoch"]["sumA"] = "1"
        self.old["budget"].update(modelCount=1, models=[dict(model=other, epoch=20, weight="1",
            capitalSompi="1", reservedSompi=0, availableSompi=0, availableBlockUnits=301000000,
            cPermille=1000, coefficientSource="commonAdmissionEpoch")])
        self.old["models"][other]["selectedEpochAllocation"] = dict(epoch=20, epochStartDaa=32800,
            weight="1", availableSompi=0, availableBlockUnits=300000000)
        item = history.audit_history(self.fleet(self.old))["models"][0]
        self.assertEqual(item["epoch20GrossBlockUnits"], 0)
        self.assertNotIn("epoch20Bootstrap", item["missingEvidence"])
        self.assertIn("epoch19BootstrapAcceptanceHistory", item["missingEvidence"])

    def test_replay_weights_use_all_720_legacy_units_even_at_last_daa(self):
        for daa in (33520, 34026, 34239):
            with self.subTest(daa=daa):
                report = self.audit(self.promoted(daa=daa))
                row = report["legacyRoll"]["evidence"][0]
                self.assertEqual(row["grossEpochBlockUnits"], 614222)
                self.assertTrue(row["belowOneFullLead"])
                self.assertEqual(row["candidateBlockUnitDeficit"], None if daa == 34239 else 0)
                self.assertIn("remainingTransitionsThroughNextBoundary", report["models"][0]["missingEvidence"])
                for flag in ("migrationAuthorized", "selectedAncestryConfirmed", "lifetimeNonUseConfirmed"):
                    self.assertIs(report[flag], False)
                    self.assertIs(report["legacyRoll"][flag], False)
                self.assertIs(report["signingAuthorized"], False)
                self.assertIs(report["deploymentAuthorized"], False)

    def test_rc3_skipped_boundary_never_adds_phantom_blocks_or_extends_roll(self):
        snap = self.promoted()
        # A three-DAA jump. Exactly the same first and second ticks of
        # accrual as in the normal opening fixture, with a shorter epoch.
        snap["point"].update(daa=33523, virtualDaa=33523, nowDaa=33524)
        snap["allocation"]["nowDaa"] = 33524
        b = snap["budget"]
        b.update(nowDaa=33524, nextAllocationEpochDaa=34243)
        b["epoch"]["startDaa"] = 33523
        for status in snap["models"].values():
            status.update(nowDaa=33524)
            if status["selectedEpochAllocation"]:
                status["selectedEpochAllocation"]["epochStartDaa"] = 33523
        roll = self.audit(snap)["legacyRoll"]
        self.assertEqual((roll["openedDaa"], roll["nextEpochDaa"], roll["reportedNextEpochDaa"]),
                         (33523, 34240, 34243))
        row = roll["evidence"][0]
        self.assertEqual(row["grossEpochBlockUnits"], 717_000_000 * int(row["selectedWeight"]) //
                         int(row["selectedWeightSum"]))
        self.assertEqual((row["blockUnitDeficit"], row["candidateBlockUnitDeficit"]), (0, 0))
        self.assertEqual(b["nextAllocationEpochDaa"], 34243)
        b["nextAllocationEpochDaa"] = 34242
        with self.assertRaises(ValueError):
            self.audit(snap)
        b["nextAllocationEpochDaa"] = 34243
        snap["models"][self.roster[0]]["nextAllocationBoundaryDaa"] = 34243
        with self.assertRaises(ValueError):
            self.audit(snap)

    def test_full_unit_at_equality_or_above_cannot_exclude_ordinary_use(self):
        for capitals in [(1, 1, 19, 74), (1, 1)]:
            row = self.audit(self.promoted(capitals))["legacyRoll"]["evidence"][0]
            self.assertEqual(row["grossEpochBlockUnits"], 1000000 if len(capitals) == 4 else 360000000)
            self.assertFalse(row["belowOneFullLead"])
            self.assertIn("fullLeadNotExcludedByCap", row["flags"])

    def test_zero_remaining_is_not_the_gross_ceiling(self):
        s = self.promoted((1, 1), daa=33521)
        r = s["budget"]["models"][0]
        quoted = s["models"][history.CLASS]["selectedEpochAllocation"]
        quoted.update(availableBlockUnits=0, availableSompi=r["availableSompi"]-1)
        r.update(availableBlockUnits=500000, reservedSompi=1, availableSompi=r["availableSompi"]-1)
        row = self.audit(s)["legacyRoll"]["evidence"][0]
        self.assertEqual(row["blockUnitDeficit"], 1000000)
        self.assertEqual(set(row["flags"]), {"fullLeadNotExcludedByCap", "rewardReserved",
                                             "blockRoomBelowGross", "saturatedSelectedRoom"})

    def test_zero_floor_can_hide_a_deficit_in_the_next_quote(self):
        s = self.promoted((1, 10000))
        s["budget"]["models"][0]["availableBlockUnits"] = 0
        row = self.audit(s)["legacyRoll"]["evidence"][0]
        self.assertEqual(row["blockUnitDeficit"], 0)
        self.assertEqual(row["candidateBlockUnitDeficit"], 1)
        self.assertIn("blockRoomBelowGross", row["flags"])

    def test_changed_peer_and_identical_but_invalid_fleet_are_rejected(self):
        after = self.fleet(self.promoted())
        after[1][0]["importEpoch"] += 1
        with self.assertRaisesRegex(ValueError, "peer"):
            history.audit_history(self.fleet(self.old), after)
        for fault in ("profile", "allocation", "market", "pool", "denominator", "roll"):
            with self.subTest(fault=fault), self.assertRaises(ValueError):
                s = self.promoted()
                if fault == "profile":
                    before = self.fleet(self.old)
                    for p, _ in before:
                        p["params"] = "00"*32
                    history.audit_history(before)
                    continue
                if fault == "allocation":
                    s["allocation"]["pendingSinceEpoch"] = 20
                if fault == "market":
                    s["models"][history.CLASS]["marketMigrationPending"] = True
                if fault == "pool":
                    s["budget"]["firstLeadPool"] = {}
                if fault == "denominator":
                    s["budget"]["epoch"]["sumA"] = "1"
                if fault == "roll":
                    s["point"]["daa"] = 34240
                self.audit(s)
