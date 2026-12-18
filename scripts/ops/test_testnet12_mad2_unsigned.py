"""No key or network required. Amount boundaries use the pinned unsigned measurements."""
import unittest
from unittest.mock import Mock, patch

import testnet12_mad2_unsigned as probe
import testnet12_registrant_observation as reg
from test_testnet12_registrant_observation import Peer, CP, output


def row(size, compute, transient, fee):
    return dict(bytes=size, computeMass=compute, transientMass=transient, storageMass=0, feeSompi=fee,
                minimumChangeSompi=221910, minimumRelaySompi=compute*10, positiveChange=True, nonDustChange=True)


class UnsignedPricing(unittest.TestCase):
    def setUp(self):
        self.report = dict(probe.IDENTITY, blockMassLimit=500000, unsignedOnly=True,
                           enrollment=row(20980, 39181, 113884, 489762), consent=row(39524, 57725, 188060, 721562))
        self.coin = dict(outpoint=probe.CONSENT_FEE_INPUT, amount=probe.CONSENT_INPUT_SOMPI, scriptVersion=0,
                         scriptHex=probe.SCRIPT[4:], present=True, blockDaaScore=400, isCoinbase=True)
        self.read = dict(available=True, sink=CP["block"], virtualDaa=CP["virtualDaa"], reserveBalances=[],
                         outpoints=[self.coin])

    def test_mass_is_checked_independently(self):
        r = probe.check_quote(self.report, 10_000_000)
        self.assertEqual(r["combinedFeeSompi"], 1211324)
        self.assertEqual(r["combinedMass"], dict(computeMass=96906, transientMass=301944, storageMass=0))
        self.assertTrue(r["pairAloneWithinMass"] and r["bothNonDust"])
        self.report["enrollment"]["storageMass"] = 12404759
        r = probe.check_quote(self.report, 711672)
        self.assertTrue(r["bothNonDust"])
        self.assertFalse(r["pairAloneWithinMass"])

    def test_refuse_mixed_quote_or_noncanonical_fields(self):
        for k, v in (("params", "00"*32), ("unsignedOnly", 1), ("blockMassLimit", True)):
            with patch.dict(self.report, {k:v}), self.assertRaises(ValueError):
                probe.check_quote(self.report, 10_000_000)
        for k, v in (("feeSompi", 489761), ("bytes", 39524), ("storageMass", False), ("nonDustChange", 1),
                     ("amount", 1), ("minimumRelaySompi", 1)):
            with patch.dict(self.report["enrollment"], {k:v}), self.assertRaises(ValueError):
                probe.check_quote(self.report, 10_000_000)

    def test_no_change_or_dust(self):
        a = self.report["enrollment"]
        a.update(nonDustChange=False, positiveChange=False, storageMass=None)
        self.assertIsNone(probe.check_quote(self.report, 489762)["combinedMass"])
        a.update(positiveChange=True, storageMass=12404832)
        self.assertFalse(probe.check_quote(self.report, 711671)["bothNonDust"])
        with self.assertRaises(ValueError):
            probe.check_quote(self.report, 711672)

    def consent(self, stake=False, pool=None, locks=()):
        rpc = Mock()
        rpc.call.side_effect = [self.read, dict(available=stake), dict(entries=pool or [])]
        return probe.consent_amount(rpc, CP, set(locks))

    def test_consent_identity_maturity_and_clock(self):
        self.assertEqual(self.consent(), probe.CONSENT_INPUT_SOMPI)
        for k, v in (("scriptHex","aa"), ("blockDaaScore",401), ("amount",1), ("present",1), ("isCoinbase",0)):
            with patch.dict(self.coin, {k:v}), self.assertRaises(ValueError):
                self.consent()
        with patch.dict(self.read, virtualDaa=1000), self.assertRaises(ValueError):
            self.consent()

    def test_consent_held_staked_or_pending(self):
        tx, i = probe.CONSENT_FEE_INPUT.split(":")
        pending = dict(transaction=dict(inputs=[dict(previousOutpoint=dict(transactionId=tx, index=int(i)))]))
        for opts in [dict(locks=[probe.CONSENT_FEE_INPUT]), dict(stake=True), dict(stake=None),
                     dict(pool=[dict(sending=[], receiving=[pending])])]:
            with self.assertRaises(ValueError):
                self.consent(**opts)

    def test_only_unexcluded_amounts_reach_pricing(self):
        peer = Peer()
        peer.rows.append(output(2, amount=999))
        locks = {probe.point(peer.rows[0]["outpoint"])}
        pricing = Mock(return_value=dict(fundingSelected=False))
        r = reg.inspect_outputs(peer, "dummy", "0000aa", locks, CP, pricing=pricing)
        pricing.assert_called_once_with(peer, CP, [999], locks)
        self.assertFalse(r["unsignedPricing"]["fundingSelected"])
        peer.stake = True
        reg.inspect_outputs(peer, "dummy", "0000aa", locks, CP, pricing=pricing)
        pricing.assert_called_with(peer, CP, [], locks)
