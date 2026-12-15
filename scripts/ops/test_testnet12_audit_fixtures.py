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

    def test_legacy_red_escrow_and_source_coinbase_are_separate(self):
        roles = ["parent"] * 23 + ["blue"] * 38 + ["red"]
        cases, claims, rows = [], [], []
        for i, role in enumerate(roles):
            cid = audit.RED_CLAIM if role == "red" else str(i)
            parent = role == "parent"
            cases.append(dict(cid=cid, role=role, carrier=i, daa=10, mergeDaa=12, final=20, merge=100, parent=i if parent else -1))
            claims.append(dict(cid=cid, carrier=i, daa=10, final=20, chain=parent, amount=273_672_375_819))
            rows.append(dict(claim=cid, source=i, sourceDaa=10, merge=100, role=role, coinbase=i+200,
                             accepted=parent, outputCount=6, mergeOutputs=0, matches=4, equalValues=True))
        totals = dict(subsidy=27_562_844_868_000, escrow=19_845_248_304_960, buyback=992_262_415_248, net=18_852_985_889_712)

        def check(entries):
            return audit.check_legacy_escrow(cases, dict(rows=claims), dict(rows=entries, totals=totals))

        result = check(rows[::-1])
        self.assertEqual(result["sourceCoinbasesAccepted"], 23)
        self.assertEqual(result["red"]["recordedFinalDaa"], 20)
        self.assertIs(result["workAcceptanceReplayVerified"], False)
        self.assertFalse(result["red"]["sourceCoinbaseAccepted"])
        self.assertTrue(result["red"]["equalValues"])
        self.assertEqual((result["maturity"], result["payment"]), ("undetermined", "undetermined"))
        self.assertNotEqual(result["coverageAmountSompi"], totals["net"])
        for bad in [rows[:-1], rows[:-1] + [rows[0]]]:
            with self.assertRaisesRegex(ValueError, "duplicate or missing"):
                check(bad)
        for change in [dict(coinbase=200), dict(source=0), dict(merge=101), dict(sourceDaa=11),
                       dict(accepted=True), dict(role="blue")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                check(rows[:-1] + [dict(rows[-1], **change)])
        totals["net"] += 1
        with self.assertRaisesRegex(ValueError, "escrow totals"):
            check(rows)

    def test_escrow_digest_checked_before_parsing(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        with TemporaryDirectory() as root:
            path = Path(root) / "escrow21.json"
            path.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "changed audit fixture"):
                audit.read_pinned(path, audit.ESCROW_SHA256)
