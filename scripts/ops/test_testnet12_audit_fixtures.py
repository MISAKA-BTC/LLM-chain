import unittest
import testnet12_audit_fixtures as audit


class AuditFixtures(unittest.TestCase):
    def test_fee_lineage_must_terminate_in_a_matching_live_output(self):
        document = {"results": {}, "spent": []}
        for name, n in zip("bcd", (315, 232, 209)):
            document["spent"].extend([name + str(i), 0, name + str(i + 1)] for i in range(n))
            document["results"][name] = dict(live=[[name + str(n)]], spent=n, unseen=[])
        document["results"]["a"] = dict(live=[], spent=0, unseen=list("wxyz"))
        self.assertEqual(len(audit.fee_rows(document).splitlines()), 763)
        b = document["results"]["b"]["live"][0]
        unknown = document["results"]["a"]["unseen"]
        b[0], unknown[0] = unknown[0], b[0]
        with self.assertRaisesRegex(ValueError, "unconfirmed endpoint"):
            audit.fee_rows(document)

    def test_carriers_are_not_acceptances_or_payment_proof(self):
        peers = {n: dict(digest="same", mergeDaa=18287, members=106, sources=[[i] for i in range(3)]) for n in "abcd"}
        origin = dict(tx="069b2ac821235f1", accept="e789bfd37279b2c", sources=[[i, "round", "one"] for i in range(3)])
        roles = ["parent"] * 23 + ["blue"] * 38 + ["red"]
        cases = [dict(cid=i, role=role, carrier=i, daa=i, final=i+1) for i, role in enumerate(roles)]
        coverage = dict(rows=[dict(row, chain=row["role"] == "parent") for row in cases])

        def check(*rows):
            return audit.check_merge(peers, dict(rows=rows), cases, coverage)

        report = check(origin)
        self.assertEqual((report["roundSources"], report["acceptanceRows"]), (3, 1))
        self.assertFalse(report["ledgerReplayVerified"] or report["feeAccountingVerified"])
        with self.assertRaisesRegex(ValueError, "acceptance"):
            check(origin, origin)
        peers["d"]["digest"] = "different"
        with self.assertRaisesRegex(ValueError, "peer divergence"):
            check(origin)
        peers["d"]["digest"] = "same"
        origin["sources"][0][1] = "red"
        with self.assertRaisesRegex(ValueError, "different role"):
            check(origin)
