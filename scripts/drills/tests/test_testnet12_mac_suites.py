import unittest

from testnet12_mac_suites import suite


class MacSuiteTests(unittest.TestCase):
    name = "module::job"
    summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s"

    def read(self, body, name=None, summary=None):
        suite(f"running 1 tests\ntest {name or self.name} ... {body}\n{summary or self.summary}\n",
              1, [name or self.name])

    def test_nested_result_cannot_certify_outer_case(self):
        self.read("trace message\nok")
        for body in ("ignored", "ignored\nok", "FAILED\nok", "trace\ntest other ... ok",
                     "trace\nrunning 1 test\ntest child ... ok", "ok\ntest module::job ... ok"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                self.read(body)
        with self.assertRaises(ValueError):
            self.read("ok", summary=self.summary.replace("0 filtered", "1 filtered"))

    def test_retained_bytes_belong_to_named_test(self):
        name = "replay::shortest_registered_job_retains_authenticated_tiles"
        self.read("archive_bytes=343216384\nok", name)
        for body in ("ok", "archive_bytes=3432163840\nok", "other\nok\ntest next ... archive_bytes=343216384\nok"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                self.read(body, name)
