"""Independent unsigned-quota wire and peer-evidence checks; no network access."""
import copy
import hashlib
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from gc2_conditional_four import compare, verify_quote, verify_status


class ConditionalQuoteTests(unittest.TestCase):
    def setUp(self):
        self.tip, self.origin, self.profile, self.terms = (f"{n:02x}" * 64 for n in range(1, 5))
        self.counts = [48, 16, 16, 16, 3, 1, 1]
        domain = b"MISAKA/PALW/GC2/conditional-marker-allocation/v6"
        message = bytes.fromhex("0600" + self.origin + self.terms + "30001000100010000300010001000101")
        self.quote = dict(version=6, point=self.tip, origin=self.origin, profile=self.profile, terms=self.terms,
                          acceptedDaa=10, placements=[], conditionalQuotas=dict(stage_units=self.counts, original=1, g14=1),
                          adopted=True, signableAtCandidate=False, currentCandidateBlue=101, currentCandidateDaa=10,
                          commitment=hashlib.sha3_512(domain + message).hexdigest())

    def verify(self, row):
        verify_quote(row, self.tip, self.origin, self.profile, 10)

    def test_wire_and_tampering(self):
        self.verify(self.quote)
        for key, value in (("terms", self.origin), ("commitment", self.origin), ("placements", [1]),
                           ("claimEdges", [18, 38]), ("version", 4), ("acceptedDaa", 11)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify(dict(self.quote, **{key: value}))
        changed = copy.deepcopy(self.quote)
        changed["conditionalQuotas"]["stage_units"][0] = 47
        with self.assertRaises(ValueError):
            self.verify(changed)

    def test_match_requires_four_independent_nodes_and_same_state(self):
        rows = [dict(peer=str(i), header={"palw":self.tip}, reply=dict(found=True, available=True, row=self.quote)) for i in range(4)]
        self.assertEqual(compare(rows), "reviewOnly")
        signable = dict(self.quote, signableAtCandidate=True)
        with self.assertRaises(ValueError):
            self.verify(signable)
        signable["point"] = self.origin
        verify_quote(signable, self.origin, self.origin, self.profile, 10)
        eligible = [dict(row, reply=dict(row["reply"], row=signable)) for row in rows]
        self.assertEqual(compare(eligible), "conditionalOffer")
        with self.assertRaises(ValueError):
            compare([rows[0], *rows[:3]])
        changed = copy.deepcopy(rows)
        changed[1]["header"]["palw"] = self.terms
        with self.assertRaises(ValueError):
            compare(changed)
        for r in rows:
            r["reply"] = dict(found=False, available=True, row={"reason":"shared stock occupied"})
        self.assertEqual(compare(rows), "refused")

    def test_consumed_pair_requires_one_claim_and_distinct_blocks(self):
        row = dict(statusViewVersion=6, version=6, status="servicesCompleted", point=self.tip,
                   reservation=self.origin, candidateBlue=102, candidateDaa=54, profile=self.profile,
                   slot=self.terms, commitment=self.tip, sourceUnits=self.counts, paidUnits=self.counts,
                   stages=[dict(stage=i, unitQuota=n) for i, n in enumerate(self.counts)],
                   claimUse=dict(claim=self.tip, originalBlock=self.origin, g14Block=self.terms))
        verify_status(row, self.tip, self.origin, 102, 54)
        for key, value in (("originalBlock", None), ("g14Block", self.origin)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify_status(dict(row, claimUse=dict(row["claimUse"], **{key: value})), self.tip, self.origin, 102, 54)
        with self.assertRaises(ValueError):
            verify_status(dict(row, paidUnits=[49, *self.counts[1:]]), self.tip, self.origin, 102, 54)

    def test_common_terminal_requires_original_deadline_and_omits_unknown_wire_version(self):
        row = dict(statusViewVersion=6, version=None, status="unactivatedTerminal", point=self.tip,
                   reservation=self.origin, candidateBlue=102, candidateDaa=54, evidenceDeadlineDaa=50,
                   settledDaa=53, stateDaa=53, serviceBudget=self.profile)
        verify_status(row, self.tip, self.origin, 102, 54)
        verify_status(dict(row, version=6, claimUse=dict(claim=None, originalBlock=None, g14Block=None)),
                      self.tip, self.origin, 102, 54)
        for change in (dict(settledDaa=50), dict(stateDaa=52), dict(version=6)):
            with self.assertRaises(ValueError):
                verify_status(dict(row, **change), self.tip, self.origin, 102, 54)
