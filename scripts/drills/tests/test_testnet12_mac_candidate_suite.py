import unittest

from testnet12_mac_candidate_suite import check_batch, check_samples


class CandidateTests(unittest.TestCase):
    def test_resource_history(self):
        check_samples([[1, 11], [2, 10]], 10)
        for data in ([], [[1, 9]], [[2, 12], [2, 11]], [[3, 12], [2, 11]], [[True, 12]]):
            with self.subTest(data=data), self.assertRaises(ValueError):
                check_samples(data, 10)

    def test_invocation_and_nested_evidence(self):
        row = dict(path="/exe", sha256="a"*64)
        source = "c"*40
        log_hash = "b"*64
        command = ["/exe", "--test-threads=1", "--exact", "parent"]
        receipt = dict(command=command, source=source, exeSha256=row["sha256"], cases=["parent"],
                       ignored=[], exit=0, seconds=0.1, logSha256=log_hash)
        summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.01s"
        start = "running 1 test\ntest parent ... \n"
        child = "running 1 test\ntest child ... ok\n" + summary + "\n"
        good = start + child + "ok\n" + summary
        args = (source, row, ["parent"], ["--exact", "parent"], 3, [], log_hash)
        check_batch(receipt, good, *args)
        for changes in (dict(exit=False), dict(exit=1), dict(seconds=0), dict(logSha256="other"),
                        dict(source="other"), dict(exeSha256="other"), dict(command=command[:-1]),
                        dict(cases=["child"]), dict(ignored=["parent"])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                check_batch(receipt | changes, good, *args)
        for bad in (start+child, start+child+summary, start+child+"FAILED\n"+summary,
                    good.replace("test parent", "test child"), good+"\n"+summary):
            with self.subTest(text=bad), self.assertRaises(ValueError):
                check_batch(receipt, bad, *args)
