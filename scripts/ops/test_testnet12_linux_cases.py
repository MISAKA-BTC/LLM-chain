import unittest

from testnet12_linux_cases import CHILD, LOOPBACK, PARENT, validate, verify


def summary(n):
    return f"test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"


CHILD_LOG = f"running 1 test\ntest {CHILD} ... ok\n" + summary(1)
BLOCK = f"running 1 test\ntest {PARENT} ... startup\n" + CHILD_LOG * 2 + "ok\n" + summary(1)
PAGES = f"running 1 test\ntest pages ... transport\n{LOOPBACK}\nok\n" + summary(1)
LOG = BLOCK + PAGES
NAMES = [PARENT, "pages"]
WALLET = "running 2 tests\ntest a ... ok\ntest b ... ok\n" + summary(2)


class Cases(unittest.TestCase):
    def test_nested(self):
        self.assertEqual(validate(LOG, NAMES), dict(distinct=2, subprocesses=2, groups=2))

    def test_wallet(self):
        self.assertEqual(validate(WALLET, ["a", "b"], wallet=True)["distinct"], 2)

    def test_bad_logs(self):
        for label, text in {
            "missing child": LOG.replace(CHILD_LOG, "", 1),
            "wrong child": LOG.replace(CHILD, "fake", 1),
            "duplicate": LOG + PAGES,
            "missing": BLOCK,
            "missing ok": LOG.replace("\nok\n", "\n", 1),
            "cut": LOG[:-10],
            "ignored": LOG.replace("... transport", "... ignored"),
            "failed": LOG.replace("0 failed", "1 failed", 1),
            "page count": LOG.replace("pages=65", "pages=64"),
            "wrong bytes": LOG.replace("507228535", "0"),
            "duplicate counter": LOG + LOOPBACK + "\n",
            "dangling": LOG + "running 1 test\n",
            "stray": LOG + "ok\n",
            "declared count": LOG.replace("running 1 test", "running 2 tests", 1),
            "extra case": LOG + "running 1 test\ntest unplanned ... ok\n" + summary(1),
        }.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                validate(text, NAMES)

    def test_wallet_scope(self):
        for log in (WALLET.replace("0 filtered", "1 filtered"), WALLET.replace("test b", "test a"),
                    WALLET + "running 0 tests\n" + summary(0)):
            with self.assertRaises(ValueError):
                validate(log, ["a", "b"], wallet=True)

    def test_altered_manifest(self):
        with self.assertRaises(ValueError):
            verify(b'{"wallet":["a","b"]}', "wallet", WALLET.encode())


if __name__ == "__main__":
    unittest.main()
