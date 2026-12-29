"""Document-level checks only. Native executable checks run on pinned builds."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_node_release as release


def fixture():
    return dict(kind="offlineReleaseV1", network="devnet", commit="a"*40, commitPresent=True,
                os="macos", arch="aarch64", testClockCompiled=False, privateConfigCompiled=False,
                evm=True, preallocationCompiled=False, isolated=False, ordinary=True,
                paidRequested=False, requestedContractsSatisfied=True, selectionChecked=False,
                bootstrapAudited=False, signingAuthorized=False, staticChecksPassed=True,
                genesis="b"*128, params="c"*64, schedule="d"*64,
                checks=[dict(stage=s, reason="REVIEW_HOLD" if s == "NonRewardQf1" else "",
                             required=False, status="NotApplicable")
                        for s in ("Release", "Genesis", "Duties", "Exec", "Market", "NonRewardQf1")])


def check(doc, code=0, build="ordinary", paid=False):
    with patch.object(release.sys, "platform", "darwin"), patch.object(release.platform, "machine", return_value="arm64"):
        return release.verify(doc, code, "devnet", "a"*40, build, paid)


class Release(unittest.TestCase):
    def test_pins_come_from_outside_the_report(self):
        self.assertEqual(check(fixture()), ("b"*128, "c"*64, "d"*64))
        for k, v in dict(commit="e"*40, arch="arm64", os="linux", network="testnet-10",
                         schedule="0"*64, genesis="d"*64, isolated=True, selectionChecked=True,
                         signingAuthorized=True, staticChecksPassed=1, checks=[]).items():
            with self.subTest(k=k), self.assertRaises(ValueError):
                check(dict(fixture(), **{k: v}))

    def test_dependency_clock_disqualifies_the_ordinary_build(self):
        doc = dict(fixture(), testClockCompiled=True)
        with self.assertRaises(ValueError):
            check(doc)
        with self.assertRaises(ValueError):
            check(doc, build="core-clock")
        doc.update(ordinary=False, staticChecksPassed=False)
        check(doc, code=1, build="core-clock")
        with self.assertRaises(ValueError):
            check(doc, code=1, build="private-clock")
        doc.update(privateConfigCompiled=True)
        check(doc, code=1, build="private-clock")

    def test_missing_duty_requires_specific_failure_and_failed_exit(self):
        doc = dict(fixture(), paidRequested=True, requestedContractsSatisfied=False, staticChecksPassed=False)
        with self.assertRaises(ValueError):
            check(doc, code=1, paid=True)
        doc["checks"].append(dict(stage="Duties", required=True, contract="producer identity", status="Missing"))
        with self.assertRaises(ValueError):
            check(doc, paid=True)
        check(doc, code=1, paid=True)

    def test_mismatched_digest_never_executes(self):
        with patch.object(release.subprocess, "run") as launch:
            with self.assertRaises(ValueError):
                release.run(Path(__file__), "a"*40, "b"*64, "ordinary")
            launch.assert_not_called()
