"""Synthetic ordinary T12 bond snapshots and bounded read-only retry tests."""
from copy import deepcopy
from unittest.mock import patch
import unittest

import testnet12_mad2_capacity as cap
from smol_admission_carriers import CONSENT_FEE_INPUT, CONSENT_INPUT_SOMPI, SCRIPT


class Capacity(unittest.TestCase):
    def setUp(self):
        level = cap.SEAT_PRINCIPAL
        block = "ab"*64
        cp = dict(daa=31000, virtualDaa=31000, block=block)
        facts, details, coins, seats = [], [], [], []
        for i, bond in enumerate(cap.service_points(cap.OLD_CUT)):
            tx, index = bond.split(":")
            operator = str(i+1)*128
            seats.append(dict(transactionId=tx, index=int(index), operator=operator))
            facts.append(dict(bond=bond, publicKeyDigest=str(i+1)*64, chainPoint=block,
                              daaScore=31000, bondOperatorId=operator, bondCollateral=4*level,
                              bondCommitted=str(level), bondAccuserExposure="0", bondExposureCeiling=str(2*level)))
            details.append(dict(version=1, kind="palwBondDetail", bond=bond, operatorId=operator, status="active",
                                nowDaa=31001, registeredDaa=0, collateralSompi=4*level))
            coins.append(dict(outpoint=bond, present=True, amount=4*level))
        coins.append(dict(outpoint=CONSENT_FEE_INPUT, amount=CONSENT_INPUT_SOMPI, present=True,
                          scriptVersion=0, scriptHex=SCRIPT[4:], blockDaaScore=20000, isCoinbase=False))
        pool = dict(point=block, exposureSompi=level, commonRolesActive=True, maxCandidates=4096, seats=seats)
        reads = dict(available=True, sink=block, virtualDaa=31000, outpoints=coins, reserveBalances=[])
        self.data = dict(cp=cp, facts=facts, inputs=dict(bondDetails=details, reads=reads, pool=pool),
                         probes=[dict(pool, exposureSompi=level+1, seats=[])])
        self.rows = [dict(who=dict(cap.IDENTITY, peer=str(i), importEpoch=1), start=100+i, end=110, data=self.data)
                     for i in range(4)]

    def test_at_boundary_not_a_reservation(self):
        for n in (3, 4):
            report = cap.summarize(self.rows[:n])
            self.assertEqual(report["commonMatchesAtPrincipal"], 4)
            self.assertEqual(report["reasons"], [])
            self.assertTrue(all(s["matchesEstimate"] and not s["matchesOneAboveEstimate"] for s in report["seats"]))
            self.assertFalse(report["reservationMadeByProbe"] or report["enrollmentEligibilityProven"]
                             or report["ownerConsentConfirmed"] or report["signingAuthorized"])

    def test_estimate_is_not_selection(self):
        self.data["inputs"]["pool"]["seats"].pop()
        report = cap.summarize(self.rows)
        self.assertEqual(report["commonMatchesAtPrincipal"], 3)
        self.assertIn("mad2_service_bond_not_in_common_inventory", report["reasons"])
        self.assertFalse(report["seats"][-1]["matchesRequiredAmount"])

    def test_different_clocks_and_identity(self):
        for field, value in [("chainPoint", "bc"*64), ("daaScore",31001), ("bondOperatorId","e"*128),
                             ("publicKeyDigest","2"*64), ("bond", "abcd:1"), ("bondExposureCeiling", "0")]:
            with self.subTest(field=field), patch.dict(self.data["facts"][0], {field:value}), self.assertRaises(ValueError):
                cap.summarize(self.rows)
        with patch.dict(self.data["inputs"]["bondDetails"][0], nowDaa=31000), self.assertRaises(ValueError):
            cap.summarize(self.rows)

    def test_missing_or_mixed_thresholds(self):
        for change in (dict(probes=[]), dict(probes=self.data["probes"]*2),
                       dict(probes=[dict(self.data["probes"][0], point="aa"*64)])):
            with patch.dict(self.data, change), self.assertRaises(ValueError):
                cap.summarize(self.rows)
        with patch.dict(self.data["probes"][0], seats=[dict(self.data["inputs"]["pool"]["seats"][0],
                                                            operator="e"*128)]), self.assertRaises(ValueError):
            cap.summarize(self.rows)

    def test_disjoint_or_changed_observation(self):
        for change in [dict(start=111,end=112), dict(who=self.rows[1]["who"]),
                       dict(data=dict(deepcopy(self.data), probes=[]))]:
            with patch.dict(self.rows[0], change), self.assertRaises(ValueError):
                cap.summarize(self.rows)

    def test_accuser_and_uint128(self):
        row = dict(self.data["facts"][0], bondCollateral=25, bondExposureCeiling="12", bondCommitted="8",
                   bondAccuserExposure="15")
        self.assertEqual(cap.estimate(row), 2)
        self.assertEqual(cap.estimate(dict(row, bondCommitted=str(2**128-1))), 0)
        for value in (True, -1, "00", "+1", "1.0", str(2**128)):
            with self.assertRaises(ValueError):
                cap.estimate(dict(row, bondCommitted=value))

    def test_stale_inventory_discards_entire_attempt(self):
        calls = [0]*4
        def read(i):
            calls[i] += 1
            if calls[i] == 1 and i == 1:
                raise RuntimeError(cap.TB1_UNAVAILABLE)
            if calls[i] == 1:
                return dict(self.rows[i], start=1, end=2)
            return self.rows[i]
        with patch.object(cap, "sample", side_effect=read):
            self.assertEqual(cap.collect(range(4))["candidateReadAttempts"], 2)
        self.assertEqual(calls, [2]*4)

    def test_stale_does_not_hide_other_failure_or_repeat_indefinitely(self):
        def read(i):
            if i == 0:
                raise RuntimeError(cap.TB1_UNAVAILABLE)
            raise ValueError("malformed")
        with patch.object(cap, "sample", side_effect=read), self.assertRaisesRegex(ValueError, "malformed"):
            cap.collect(range(4))
        with patch.object(cap, "sample", side_effect=RuntimeError(cap.TB1_UNAVAILABLE)) as calls:
            with self.assertRaises(RuntimeError):
                cap.collect(range(4))
            self.assertEqual(calls.call_count, 8)
