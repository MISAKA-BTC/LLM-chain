import copy
import unittest

from testnet12_pq_migration_inputs import KINDS, MARKET_COUNTS, check, template


def digest(value, width=128):
    return f"{value:0{width}x}"


def fixture():
    result = template()
    inventory, migration = result["inventory"], result["migration"]
    inventory["coverage"] = {kind: digest(i + 1, 64) for i, kind in enumerate(KINDS)}
    market = {"reconciliation": digest(99, 64), **dict.fromkeys(MARKET_COUNTS, 0)}
    inventory["market"], migration["market"] = market.copy(), market.copy()
    spend = dict(id=digest(1), kind="nativeUtxo", asset=digest(3), owner=digest(4), quantity="100", terms=digest(5))
    keep = dict(id=digest(2), kind="evmBalance", asset=digest(7), owner=digest(8), quantity="200", terms=digest(9))
    inventory["rights"] = [spend, keep]
    migration["rights"] = [dict(spend, disposition="migrate", recipient=digest(6)),
                           dict(keep, disposition="freeze", recipient=keep["owner"])]
    migration["registrations"] = [
        dict(owner=spend["owner"], recipient=digest(6), pqKey=digest(11), statement=digest(12),
             legacySignature=digest(13, 64), pqPossessionSignature=digest(14, 64), verificationReceipt=digest(15, 64))
    ]
    debt = dict(id=digest(16), asset=digest(7), beneficiary=digest(4), liableParty=digest(8),
                quantity="19", contract=digest(17), dueDaa=1, status="contested", reader=digest(18))
    inventory["obligations"], migration["obligations"] = [debt.copy()], [debt.copy()]
    return result


class MigrationInputsTests(unittest.TestCase):
    def test_reconciles_rights_without_exporting_identities(self):
        result = check(fixture())
        self.assertEqual(result["migratedRights"], 1)
        self.assertEqual(result["frozenRights"], 1)
        self.assertEqual(result["preservedObligations"], 1)
        self.assertEqual(result["matchedRegistrations"], 1)
        self.assertEqual(result["rightsByKind"]["nativeUtxo"], 1)
        self.assertEqual(result["rightsByKind"]["evmBalance"], 1)
        self.assertNotIn("registrations", result)

    def test_unsigned_or_unregistered_migration_fails(self):
        with self.assertRaises(ValueError):
            check(template())
        for field in ("legacySignature", "pqPossessionSignature", "verificationReceipt"):
            data = fixture()
            data["migration"]["registrations"][0][field] = None
            with self.subTest(field=field), self.assertRaises(ValueError):
                check(data)
        data = fixture()
        data["migration"]["registrations"].clear()
        with self.assertRaises(ValueError):
            check(data)

    def test_duplicate_missing_changed_or_reallocated_rights_fail(self):
        mutations = (
            lambda rows: rows.append(rows[0].copy()),
            lambda rows: rows.pop(),
            lambda rows: rows[0].update(quantity="0100"),
            lambda rows: rows[0].update(recipient=digest(50)),
            lambda rows: rows[1].update(recipient=digest(50)),
            lambda rows: rows[0].update(terms=digest(50)),
        )
        for mutate in mutations:
            data = fixture()
            mutate(data["migration"]["rights"])
            with self.assertRaises(ValueError):
                check(data)

    def test_market_requires_authenticated_complete_empty_drain(self):
        for count in MARKET_COUNTS:
            data = fixture()
            for side in ("inventory", "migration"):
                data[side]["market"][count] = 1
            with self.subTest(count=count), self.assertRaises(ValueError):
                check(data)
        data = fixture()
        data["migration"]["market"]["reconciliation"] = digest(3, 64)
        with self.assertRaises(ValueError):
            check(data)

    def test_unsubmitted_market_count_is_distinct_from_positive_or_invalid_count(self):
        for value, reason in ((None, "count missing"), (1, "settlement incomplete"), (False, "reconciliation count$")):
            data = fixture()
            data["inventory"]["market"]["unpaidFees"] = value
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, reason):
                check(data)

    def test_rejects_altered_or_ambiguous_original_liabilities(self):
        for key, value in (("dueDaa", True), ("dueDaa", 2), ("status", "pending"), ("reader", digest(59))):
            data = fixture()
            data["migration"]["obligations"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                check(data)

    def test_rejects_unknown_secret_field_or_repeated_authorization(self):
        data = fixture()
        row = data["migration"]["registrations"][0]
        row["secretKey"] = "example"
        with self.assertRaisesRegex(ValueError, "^owner registration$"):
            check(data)
        data = fixture()
        first = data["migration"]["registrations"][0]
        second = copy.copy(first)
        second.update(owner=digest(77), recipient=digest(78), statement=digest(79))
        data["migration"]["registrations"].append(second)
        with self.assertRaisesRegex(ValueError, "ambiguous owner authorization evidence"):
            check(data)


if __name__ == "__main__":
    unittest.main()
