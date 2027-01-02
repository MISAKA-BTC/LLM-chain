"""Synthetic audit fixtures only. No operational evidence or permissions."""
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import tb1_session as session
import test_devnet_network_parity as parity_fixture
from test_devnet_tb1_handover import h


def final(i):
    return dict(job=h(i), claim=h(i+10), g14Claim=h(i+10), finalClaim=h(i+10),
                finalBlock=h(i+20), inference=True, fullReplay=True, paid=True)


class Session(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.path = self.root / "result.json"
        self.data = session.create("unit", "9"*40, "4"*64)
        self.data["profile"] = "synthetic-only " + self.data["commit"]
        self.rows = {r["id"]: r for r in self.data["cases"] + self.data["tb1"]}
        for row in self.rows.values():
            row["plan"] = "synthetic"
        self.artifacts = {}

    def audit(self, **kwargs):
        self.path.write_text(json.dumps(self.data))
        return session.audit(self.path, **kwargs)

    def pin(self, name, data):
        (self.root/name).write_text(json.dumps(data))
        return dict(path=name, sha256=session.matrix.evidence_digest(self.root, name))

    def attach(self, case, **changes):
        row = self.rows[case]
        name = case + "-raw.json"
        items = [self.pin(name, dict(case=case))]
        if case == "D11":
            # Exercise the real three-network and old-contract verifiers too.
            fixture = parity_fixture.Compare()
            self.addCleanup(fixture.doCleanups)
            fixture.setUp()
            items.extend(self.pin(filename, doc) for filename, doc in fixture.files.items())
            changes.update(index="index.json")
        if case in ("C05", "D05"):
            changes.update(startMs=100, endMs=43200100, cycles=360,
                           continuous=True, unattended=True, clock="monotonic" if case == "C05" else "RateClock")
        if case in session.GROUPS:
            checks = {}
            for i, (key, expected) in enumerate(row["expected"].items(), 1):
                sample = dict(outcome=expected, source=name)
                if expected in ("held", "startedOnce", "final"):
                    sample.update(starts=0 if expected == "held" else 1)
                if expected == "startedOnce":
                    sample.update(voters=[0, 2, 3], registrations=4)
                if expected == "final":
                    sample.update(final(i), normalRightsExpired=True, freshVss=True, newRoleCount=1,
                                  normalCommitteeStarted=True)
                if expected == "matched":
                    sample.update(roots={str(n):h(i) for n in range(4)}, doubleStarts=0, conflictingSignatures=0, doubleSpends=0)
                checks[key] = sample
            changes.update(checks=checks)
        doc = {k:self.data[k] for k in ("commit", "binarySha256", "profile", "session")}
        doc.update(case=case, ordinary=True, manualIntervention=False, accelerated=False, simulated=False,
                   forcedWinner=False, deadlinesChanged=False, signatureBypass=False, sources=items)
        doc.update(changes)
        self.artifacts[case] = doc
        row.update(status="PASS", result="synthetic", evidence=items+[self.pin(case+"-receipt.json", doc)])
        row["timing" if case in ("C05", "D05") else "receipt"] = case+"-receipt.json"

    def repin(self, case):
        self.rows[case]["evidence"][-1] = self.pin(case+"-receipt.json", self.artifacts[case])

    def test_init_and_interrupted_close_do_not_drop_cases(self):
        args = ["init", str(self.path), "--session", "unit", "--commit", "9"*40, "--binary-sha256", "4"*64]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(session.main(args), 0)
            with self.assertRaises(FileExistsError):
                session.main(args)
        with self.assertRaises(ValueError):
            session.audit(self.path, ready=True)
        report = self.audit(ready=True)
        self.assertEqual(report["count"], 46)
        self.assertEqual(len(report["tb1"]["NOT_RUN"]), 6)
        for row in self.rows.values():
            row.update(result="not observed", next="restore capacity")
        self.assertFalse(self.audit(close=True)["allReportedPass"])
        with redirect_stdout(io.StringIO()):
            self.assertEqual(session.main(["check", str(self.path), "--complete"]), 1)
        self.rows["halt"]["next"] = ""
        with self.assertRaisesRegex(ValueError, "resumption"):
            self.audit(close=True)
        self.data["cases"].pop()
        with self.assertRaisesRegex(ValueError, "ID"):
            self.audit(ready=True)

    def test_launch_uses_fresh_plan_for_exact_binary_and_manifest(self):
        self.data["launchSha256"] = "a"*64
        manifest = dict(session="unit", sourceCommit="9"*40, nodeBinary=dict(sha256="4"*64))
        self.audit(ready=True)
        def ready(**overrides):
            return session.ready_for_launch(self.path, dict(manifest, **overrides), launch_digest="a"*64)
        self.assertEqual(ready()["count"], 46)
        for bad in (dict(session="old"), dict(sourceCommit="7"*40), dict(nodeBinary=dict(sha256="b"*64))):
            with self.assertRaises(ValueError):
                ready(**bad)
        with self.assertRaisesRegex(ValueError, "another launch"):
            session.ready_for_launch(self.path, manifest, launch_digest="8"*64)
        self.attach("A01")
        self.audit()
        with self.assertRaisesRegex(ValueError, "fresh ledger"):
            ready()

    def test_w15_uses_exactly_the_five_pinned_models_for_court_and_final(self):
        from w15_fixture import catalog
        initial = catalog()
        models = sorted(m["model"] for m in initial)
        self.data = session.create("unit","9"*40,"4"*64,w15=True)
        self.data["profile"] = "synthetic W15 " + self.data["commit"]
        for row in self.data["cases"] + self.data["tb1"]:
            row["plan"] = "synthetic"
        plan = dict(session="unit", sourceCommit="9"*40, nodeBinary=dict(sha256="4"*64), genesis=h(19),
                    clock=dict(mode="wall"), directService={}, genesisModels=initial,
                    longRunLimits=dict(modelJobCounts=dict.fromkeys(models, 2)))
        session.bind_launch(self.data, plan, "b"*64, h(19))
        self.assertEqual(self.data["courtModels"], models)
        self.assertIn("fiveConcurrentModels", self.data["suites"]["combined"]["signals"]["B01"])
        self.assertEqual(len(self.audit(ready=True)["groups"]["NOT_RUN"]),46)
        session.ready_for_launch(self.path,plan,launch_digest="b"*64)
        receipt = dict(paidModels=[dict(final(i),model=m) for i,m in enumerate(models,1)])
        session.measured("B01", receipt, w15=True, expected_models=models)
        with self.assertRaises(ValueError):
            session.measured("B01", receipt)
        receipt["paidModels"][0]["model"] = h(990)
        with self.assertRaises(ValueError):
            session.measured("B01", receipt, w15=True, expected_models=models)
        self.data["courtModels"].pop()
        with self.assertRaises(ValueError):
            self.audit(ready=True)

    def test_direct_observation_is_bound_to_wall_launch(self):
        manifest = dict(session="unit",sourceCommit="9"*40,nodeBinary=dict(sha256="4"*64),
                        clock=dict(mode="wall"),genesis=h(19))
        args = ["init", str(self.path), "--session", "unit", "--commit", "9"*40, "--binary-sha256", "4"*64,
                "--launch",str(self.root/"manifest.json"),"--direct-genesis",h(19)]
        for change in (dict(genesis=h(20)),dict(clock=dict(mode="accelerated"))):
            self.pin("manifest.json",dict(manifest,**change))
            with self.assertRaises(ValueError):
                session.main(args)
            self.assertFalse(self.path.exists())
        self.pin("manifest.json",manifest)
        with redirect_stdout(io.StringIO()):
            self.assertEqual(session.main(args),0)
        self.assertEqual(json.loads(self.path.read_bytes())["directGenesis"],h(19))

    def test_evidence_cannot_cross_sessions_or_candidates(self):
        self.attach("A01")
        self.audit()
        for key, bad in (("commit", "5"*40), ("session", "other"), ("binarySha256", "7"*64),
                         ("profile", "old"), ("accelerated", True), ("manualIntervention", True),
                         ("forcedWinner", True), ("signatureBypass", True), ("simulated", True),
                         ("deadlinesChanged", True), ("sources", [])):
            doc = self.artifacts["A01"]
            original, doc[key] = doc[key], bad
            self.repin("A01")
            with self.subTest(field=key), self.assertRaises(ValueError):
                self.audit()
            doc[key] = original
        self.repin("A01")
        (self.root/"A01-raw.json").write_text("changed")
        with self.assertRaisesRegex(ValueError, "digest"):
            self.audit()

    def test_safety_stop_and_recovery_are_distinct(self):
        for case, key, changes in [
            ("recovery", "planAbsent", dict(outcome="held")),
            ("recovery", "expired", dict(g14Claim=h(811))),
            ("halt", "missingOrder", dict(starts=1)),
            ("restore", "prunedIBD", dict(doubleSpends=False)),
            ("restore", "alternateBranch", dict(roots={"a":h(4)})),
            ("handover", "ordinary", dict(voters=[1,1,2])),
        ]:
            self.attach(case)
            self.artifacts[case]["checks"][key].update(changes)
            self.repin(case)
            with self.subTest(case=case, key=key), self.assertRaises(ValueError):
                self.audit()
            self.attach(case)
        self.rows["intent"]["expected"].pop("withdrawn")
        with self.assertRaisesRegex(ValueError, "catalog"):
            self.audit()

    def test_synthetic_complete_still_requires_review(self):
        payment = dict(transactionId=h(200), index=3)
        fields = dict(
            A09=dict(generations=[dict(generation=g, assignment=h(g), predecessor=h(g-1) if g>1 else None,
                                       accepted=True, registrations=4, nextPrepared=True) for g in range(1,8)]),
            B01=dict(paidModels=[dict(final(i), model=h(i+50)) for i in range(1,7)]),
            B06=dict(final(4), activeBftSeats=0, previouslyAuthorized=True, votingDisabled=True),
            C01=dict(final(1), naturalAward=True, awardBlock=h(100)),
            C03=dict(mature=True, settledOutput=payment, awardBlock=h(100)),
            C05=dict(job=h(1), nextJob=h(2), nextJobAccepted=True, settledOutput=payment, reinvestedInput=payment),
        )
        for case in self.rows:
            self.attach(case, **fields.get(case, {}))
        report = self.audit(complete=True)
        self.assertTrue(report["allReportedPass"] and report["requiresEvidenceReview"])
        self.assertFalse(report["activationAuthorized"])
        for case, change in [("A09", dict(generations=fields["A09"]["generations"][:-1])),
                             ("B01", dict(paidModels=fields["B01"]["paidModels"][:1]*6)),
                             ("B06", dict(activeBftSeats=False)),
                             ("C03", dict(awardBlock=h(201))),
                             ("C05", dict(endMs=43200099)), ("D05", dict(clock="monotonic")),
                             ("D05", dict(cycles=359))]:
            self.artifacts[case].update(change)
            self.repin(case)
            with self.subTest(case=case), self.assertRaises(ValueError):
                self.audit(complete=True)
            self.attach(case, **fields.get(case, {}))
