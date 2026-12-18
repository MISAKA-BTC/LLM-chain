"""Exercise one-shot transport using only in-process mock endpoints."""
from hashlib import sha256
from io import BytesIO
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch
import zipfile

import testnet12_mad2_transport as t
from testnet12_mad2_transport import endpoint as e, canonical, document


def service(host, pins):
    return dict(unit=t.UNITS[host], sourceCommit=e.bundle.SOURCE,
                profileSha256=pins["prior"]["profile"], nativeSha256=pins["prior"]["native"],
                launcherSha256=pins["launcher"], binarySha256=pins["release"]["kaspad"],
                cliSha256=pins["release"]["misaka"], seederSha256=pins["release"]["misaka-dnsseeder"])


class Transport(TestCase):
    def setUp(self):
        self.enterContext(patch.object(t, "sources", return_value={"module": b"# isolated"}))
        self.sessions = {h: ["ssh", "test-"+h] for h in t.HOSTS}
        self.pins = {h: dict(prior=dict(profile="01"*32, native="02"*32), preview="03"*32,
                             launcher=f"{i+1:02x}"*32,
                             release={"kaspad": "05"*32, "misaka": "06"*32, "misaka-dnsseeder": "07"*32})
                     for i, h in enumerate(t.HOSTS)}
        self.conn = t.Transport("a"*40, self.sessions, self.pins)
        self.raw = canonical(dict(tip="11"*64, owner="opaque test value"))
        self.output = canonical(dict(result=True))
        self.service = service("IBM", self.pins["IBM"])
        self.run = self.enterContext(patch.object(t.subprocess, "run", side_effect=self.forward))

    def forward(self, argv, *, input, **kwargs):
        self.assertTrue(kwargs["capture_output"])
        self.assertNotIn("opaque test value", argv[-1])
        length = int(argv[-1].split("head -c ")[1].split()[0])
        blob, raw = input[:length], input[length:]
        self.assertEqual(argv[-1], t.command(blob))
        with zipfile.ZipFile(BytesIO(blob)) as z:
            policy = document(z.read("policy.json"))
            self.assertEqual(z.read("__main__.py"), t.ENTRY)
        self.assertEqual(argv[:-1], self.sessions[policy["host"]])
        self.assertEqual(sha256(raw).hexdigest(), policy["requestSha256"])
        return SimpleNamespace(returncode=0, stdout=e.execute(policy, raw))

    def test_pinned_host_and_independent_policy(self):
        expected = document(canonical(self.pins["IBM"]))
        self.pins["IBM"]["launcher"] = "ff"*32
        with patch.object(e.issuer, "execute", return_value=self.output) as op:
            self.assertEqual(self.conn.invoke("IBM", self.service, "issue", self.raw), self.output)
            op.assert_called_once_with("IBM", expected, self.service, "issue", self.raw)

    def test_wrong_host_source_and_unknown_operations_do_not_send(self):
        seat = service("seat5", self.pins["seat5"])
        self.assertRaises(ValueError, self.conn.invoke, "seat5", seat, "model-dispatch", self.raw)
        self.assertRaises(ValueError, self.conn.invoke, "seat5", seat, "model-receipt", self.raw)
        self.assertRaises(ValueError, self.conn.invoke, "IBM", seat, "ballot", self.raw)
        self.assertRaises(ValueError, self.conn.invoke, "IBM", self.service, "send", self.raw)
        self.assertRaises(ValueError, self.conn.services, "ballot")
        for k in ("cliSha256", "sourceCommit", "nativeSha256", "profileSha256", "binarySha256", "launcherSha256"):
            with patch.dict(self.service, {k: "f"*64}):
                self.assertRaises(ValueError, self.conn.install, "IBM", self.service, self.raw)
        self.run.assert_not_called()

    def test_mismatched_stdin_fails_before_any_command(self):
        policy = dict(host="IBM", action="issue", expected=self.service, pins=self.pins["IBM"],
                      requestSha256=sha256(self.raw).hexdigest())
        with patch.object(e.issuer, "execute") as op:
            self.assertRaisesRegex(ValueError, "different request", e.execute, policy, self.raw+b" ")
            op.assert_not_called()

    def test_dedicated_endpoints_and_no_issuer_fallback(self):
        with patch.object(e.issuer, "execute") as op:
            for send, target in [(self.conn.sealed, "read_signed"), (self.conn.install, "execute")]:
                with patch.object(e.first, target, return_value=self.output) as endpoint:
                    self.assertEqual(send("IBM", self.service, self.raw), self.output)
                    endpoint.assert_called_once_with("IBM", self.pins["IBM"], self.service, self.raw)
            with patch("testnet12_mad2_model_receipt.read_install", return_value=self.output) as endpoint:
                self.assertEqual(self.conn.invoke("IBM", self.service, "model-receipt", self.raw), self.output)
                endpoint.assert_called_once_with("IBM", self.pins["IBM"], self.service, self.raw)
            with patch.object(e.first, "read_native", return_value=self.output) as endpoint:
                self.assertEqual(self.conn.native("IBM", self.raw), self.output)
                endpoint.assert_called_once_with("IBM", self.raw)
            op.assert_not_called()

    def test_no_retries_or_leaking_stderr_on_error(self):
        self.run.side_effect = None
        self.run.return_value = SimpleNamespace(returncode=1, stdout=self.output, stderr=b"private")
        with self.assertRaisesRegex(ValueError, "unconfirmed") as err:
            self.conn.install("IBM", self.service, self.raw)
        self.assertNotIn("private", str(err.exception))
        self.assertEqual(self.run.call_count, 1)
        self.run.side_effect = t.subprocess.TimeoutExpired("ssh", 180)
        self.assertRaises(t.subprocess.TimeoutExpired, self.conn.invoke, "IBM", self.service, "owner", self.raw)
        self.assertEqual(self.run.call_count, 2)

    def test_ordinary_endpoints_cannot_reach_signing(self):
        pins = {h: dict(node="ab"*32, release=None) for h in t.HOSTS}
        conn = t.Transport("a"*40, self.sessions, pins)
        with patch.object(e.issuer, "execute") as op, patch.object(e.ballots, "check_seat"), \
             patch.object(e.bundle.launch, "check_file"), patch.object(e.bundle.service_unit, "observe",
             return_value=dict(pid=0)), patch.object(e.compat, "compare") as cli:
            self.assertRaises(ValueError, conn.invoke, "IBM", self.service, "issue", self.raw)
            self.assertRaises(ValueError, conn.invoke, "IBM", None, "compare", b"{}")
            states = conn.services("ordinary")
            self.assertEqual(set(states), set(t.UNITS.values()))
            self.assertTrue(all(r["result"] is None and not r["signingAllowed"] for r in states.values()))
            op.assert_not_called()
            cli.assert_not_called()

    def test_reject_duplicate_destinations(self):
        self.sessions["Host95"] = self.sessions["IBM"]
        self.assertRaises(ValueError, t.Transport, "a"*40, self.sessions, self.pins)

    def test_read_error_reports_each_unit_without_a_retry(self):
        pins = {h: dict(node="ab"*32, release=None) for h in t.HOSTS}
        conn = t.Transport("a"*40, self.sessions, pins)
        query = {"test": True}
        b = e.compat.balances
        with patch.object(b, "QUERY", b.digest(query)), patch.object(e.ballots, "check_seat"), \
             patch.object(e.bundle.launch, "check_file"), patch.object(e.bundle.service_unit, "observe",
             return_value=dict(pid=20)), patch.object(e.compat, "compare", side_effect=b.Rejected("virtual_daa_moved")):
            with self.assertRaises(ValueError) as err:
                conn.services("ordinary", tracked=query)
            for unit in t.UNITS.values():
                self.assertIn(unit+" virtual_daa_moved", str(err.exception))
            self.assertEqual(self.run.call_count, 4)
            self.assertRaisesRegex(ValueError, "unexpected reward query", conn.invoke, "IBM", None, "ordinary",
                                   canonical(dict(test=False)))

    def test_successor_requires_reward_query(self):
        pins = {h: dict(node="ab"*32, release=self.pins[h]["release"]) for h in t.HOSTS}
        conn = t.Transport("a"*40, self.sessions, pins)
        self.assertRaisesRegex(ValueError, "missing reward", conn.services, "compare")
        self.run.assert_not_called()
        self.assertRaisesRegex(ValueError, "requires reward", conn.invoke, "IBM", None, "compare", b"{}")

    def test_successor_comparison_matches_all_four_pins(self):
        pins = {h: dict(node="ab"*32, release=self.pins[h]["release"]) for h in t.HOSTS}
        conn = t.Transport("a"*40, self.sessions, pins)
        b = e.compat.balances
        def mock_compat(unit, node, *, release, tracked):
            return dict(unit=unit, signingAuthorized=False, activationAllowed=False, successorCompared=True,
                        successorCommit=e.bundle.SOURCE, successorRelease=release,
                        reader=dict(importEpoch=0, peerSha256=sha256(unit.encode()).hexdigest()),
                        tracked=dict(balancesSha256=b.BALANCES, parentsSha256="e"*64))
        query = {"test":True}
        with patch.object(b, "QUERY", b.digest(query)), patch.object(e.ballots, "check_seat"), \
             patch.object(e.bundle.launch, "check_file"), patch.object(e.bundle.service_unit, "observe",
             return_value=dict(pid=20)), patch.object(e.compat, "compare", side_effect=mock_compat) as cli:
            self.assertEqual(len(conn.services("compare", tracked=query)), 4)
            cli.side_effect = lambda *a, **kw: mock_compat(*a, **kw) | dict(successorCompared=False)
            self.assertRaisesRegex(ValueError, "wrong successor", conn.services, "compare", tracked=query)
