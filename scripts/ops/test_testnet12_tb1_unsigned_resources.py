"""Public reference data and synthetic proposals only. No signer, CLI or transport."""
import json
import unittest
from unittest.mock import patch

import testnet12_tb1_unsigned_resources as resources


class Resources(unittest.TestCase):
    def setUp(self):
        self.sheet = resources.prepare()["worksheet"]
        self.row = self.sheet["seats"][0]

    def propose(self):
        for s in self.sheet["seats"]:
            tag = s["seat"]+1
            s.update(dutyAuthorityId=f"{tag:0128x}", feeCapSompi=652062,
                     authorizedSources=[dict(transactionId="ee"*64, index=tag)],
                     archive=dict(total=4, live=2, payload=1000,
                                  pairs=[dict(directory="live", backup="second")]))

    def test_pinned_costs_and_empty_proposals(self):
        r = resources.prepare()
        ref = r["reference"]
        self.assertEqual([(s["bond"], s["splitOwner"]) for s in ref["seats"]],
                         [(7, False), (0, False), (5, False), (6, True)])
        self.assertEqual(ref["ordinaryKeyEstimateSompi"], 652062)
        self.assertEqual(ref["minimumInputForKeyWithChangeSompi"], 652063)
        self.assertEqual(ref["openingEstimatesSompi"]["total"], dict(threeSignatures=3162273, fourSignatures=3220123))
        self.assertEqual(ref["opening"]["totalCapSompi"], 3162273)
        self.assertFalse(ref["opening"]["fourSignaturesFit"])
        self.assertTrue(all(not s["unsignedDocuments"] and len(s["missingProposalFields"]) == 4
                            for s in r["proposals"]))

    def test_four_drafts_do_not_grant_any_authority(self):
        self.propose()
        self.sheet["seats"].reverse()
        with patch.object(resources.authority, "inspect", side_effect=AssertionError("unexpected CLI")):
            result = resources.prepare(self.sheet)
        for expected, proposal in zip(reversed(self.sheet["seats"]), result["proposals"], strict=True):
            self.assertEqual(proposal["archiveLivePayloadBytes"], 2000)
            self.assertEqual(proposal["missingProposalFields"], [])
            docs = resources.authority.unsigned_settings(expected["dutyAuthorityId"], 652062, **expected["archive"])
            self.assertEqual(proposal["unsignedDocuments"], {resources.authority.DOCS[k]: v for k,v in docs.items()})
        self.assertNotIn("ee"*64, json.dumps(result))
        for flag in ("signingAuthorized", "submitted", "paymentAuthorized", "authorityDocumentsChecked",
                     "archivePathsVerified", "runtimeConfigurationInstalled", "nativeAdmissionConfirmed",
                     "selectedSourcesVerified"):
            self.assertIs(result[flag], False)
        self.assertIsNone(result["recurringFeeQuoteSompi"])

    def test_archive_before_duty_and_fee_before_storage(self):
        self.propose()
        self.row["dutyAuthorityId"] = None
        self.sheet["seats"][1]["archive"] = None
        first, second = resources.prepare(self.sheet)["proposals"][:2]
        self.assertEqual(set(first["unsignedDocuments"]), {"managed-court-archives-v1.json"})
        self.assertEqual(set(second["unsignedDocuments"]), {"common-fees.json"})
        self.assertEqual(first["missingProposalFields"], ["dutyAuthorityId"])
        self.assertEqual(second["missingProposalFields"], ["archive"])

    def test_wrong_genesis_or_seat_and_extra_fields(self):
        for update in (dict(genesis="01"*64), dict(seats=self.sheet["seats"][:3]), dict(unrecognized=True)):
            with self.assertRaises(ValueError):
                resources.prepare(dict(self.sheet, **update))
        for field, value in (("bond", 0), ("seat", False), ("seat", 1), ("secret", "unexpected")):
            with self.assertRaises(ValueError):
                resources.prepare(dict(self.sheet, seats=[dict(self.row, **{field: value}), *self.sheet["seats"][1:]]))

    def test_initial_fees_service_bonds_and_consent_are_not_operating_sources(self):
        for source in resources._reference()[1]:
            txid, index = source.split(":")
            self.row["authorizedSources"] = [dict(transactionId=txid, index=int(index))]
            with self.assertRaisesRegex(ValueError, "funding overlap"):
                resources.prepare(self.sheet)

    def test_cross_seat_reuse_and_invalid_scope(self):
        self.propose()
        right = self.sheet["seats"][1]
        for k, value in (("authorizedSources", right["authorizedSources"]), ("dutyAuthorityId", right["dutyAuthorityId"]),
                         ("dutyAuthorityId", "00"*64), ("feeCapSompi", 652061), ("feeCapSompi", True)):
            with self.assertRaises(ValueError):
                resources.prepare(dict(self.sheet, seats=[dict(self.row, **{k: value}), *self.sheet["seats"][1:]]))

    def test_archive_bounds_and_directory_aliases(self):
        self.propose()
        base = self.row["archive"]
        for field, value in (("total", 4097), ("live", 5), ("live", True), ("payload", 0), ("payload", 1 << 63)):
            self.row["archive"] = dict(base, **{field: value})
            with self.assertRaises(ValueError):
                resources.prepare(self.sheet)
        for backup in ("live", "live/copy", "/elsewhere", "../other", "bad\x00path", "x"*33000):
            self.row["archive"] = dict(base, pairs=[dict(directory="live", backup=backup)])
            with self.assertRaises(ValueError):
                resources.prepare(self.sheet)


if __name__ == "__main__":
    unittest.main()
