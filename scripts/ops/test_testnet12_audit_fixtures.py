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

    def test_exec24_keeps_each_selected_position_and_each_round_permit(self):
        from copy import deepcopy

        def h(n):
            return f"{n:0128x}"

        ties = [["b", 30546, h(1), h(11), 401066066550240], ["c", 30546, h(2), h(12), 401386151200320],
                ["a", 30547, h(3), h(13), 401706235850400], ["d", 30547, h(4), h(14), 402026320500480]]
        now = {k: dict(at=k, selected=h(5), last=h(5), budget=h(5), tip=h(5), daa=30602, virtual=30602,
                       epoch=dict(accruedSompi=436915547359200)) for k in "abcd"}
        verified = dict(ties=ties, times={k: k for k in now}, members=451, signatures=451, publicKeys=2, negative=902)
        rows, groups, cases = [], [], []
        for i, size in enumerate([7, 120, 106, 120, 98]):
            first = len(rows) + 1
            ids = []
            for n in range(first, first + size):
                ids.append(h(n))
                # Deliberately allow two keys in one group.
                key = 1 + (n == 2)
                rows.append(dict(k=h(n), r=n, i=0, daa=100+i, pk=f"{key:064x}", bond=f"{key:0136x}",
                                 pre=h(2000+n), message=h(3000+n)))
            group = dict(k=h(1000+i), ids=ids, length=size, daa=101+i, first=first, last=len(rows), missing=0,
                         index=[0], distinctKeys=2 if i == 0 else 1)
            groups.append(group)
            if i < 3:
                cases.append(dict(parent=group["k"], size=size, first=first, last=len(rows)))
        checked = dict(records=235, results=rows[:235], negative=470, cases=cases, groups=3, grouped=233)
        full = dict(original=235, unique=451, extra=rows[235:], negative=902, roundPermits=451, bonds=2, keys=2, groups=groups)
        result = audit.check_exec24(verified, full, checked, now)
        self.assertEqual(set(result["positionsBySelectedHash"]), {h(i) for i in range(1, 5)})
        for label, daa, block, root, amount in ties:
            self.assertEqual(result["positionsBySelectedHash"][block],
                             dict(label=label, daa=daa, root=root, accruedSompi=amount))
        self.assertEqual(result["current"]["selected"], h(5))
        for key in ("signatureVerificationPerformed", "legacyContractReplayVerified", "redClassificationVerified",
                    "reorgVerified", "syncVerified"):
            self.assertFalse(result[key])
        for column in range(5):
            bad = deepcopy(verified)
            bad["ties"][0][column] = ties[2 if column == 1 else 1][column]
            with self.subTest(column=column), self.assertRaises(ValueError):
                audit.check_exec24(bad, full, checked, now)
        with self.assertRaisesRegex(ValueError, "selected view"):
            audit.check_exec24(verified, full, checked, dict(now, b=dict(now["b"], budget=h(6))))
        for key in ("k", "r", "bond", "message", "pre"):
            bad = deepcopy(full)
            bad["extra"][0][key] = rows[1][key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                audit.check_exec24(verified, bad, checked, now)
        a, b = groups[0]["ids"], groups[1]["ids"]
        a[0], b[0] = b[0], a[0]
        with self.assertRaisesRegex(ValueError, "wrong EXEC merge group"):
            audit.check_exec24(verified, full, checked, now)
        a[0] = b[0]
        with self.assertRaisesRegex(ValueError, "merge membership"):
            audit.check_exec24(verified, full, checked, now)
