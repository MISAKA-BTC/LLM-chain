"""Short session planning uses local fixture files only."""
from hashlib import sha256
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_session
import tb1_short_plan as short
from t12_paid_replay import CANDIDATE


def pin(path):
    return dict(path=str(path), sha256=sha256(path.read_bytes()).hexdigest())


def write(path, obj):
    path.write_text(json.dumps(obj))
    return pin(path)


class ShortPlan(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = root = Path(tmp.name).resolve()
        self.out = root / "session"
        self.reader = root / "reader"
        self.reader.write_bytes(b"fixture")
        self.launch = self.out / "launch.json"
        self.ledger = self.out / "ledger.json"
        self.base = root / "base.json"
        wire = write(root / "wire", {"wire": 1})
        econ = write(root / "economic", {"release": 1})
        self.topology = dict(profile=["devnet-1", wire["path"], wire["sha256"], econ["path"]],
                             node=[dict(node=i) for i in range(8)])
        model = json.loads(CANDIDATE.read_bytes())["classId"]
        entries, replay = [], []
        for i, selector in enumerate(("d"*128, {"successor_of": "e"*128})):
            directory = root / f"miner{i}"
            directory.mkdir()
            write(directory / "open", dict(accepted="f"*128))
            write(directory / "mine", dict(slot=0, operation=dict(stage="mine")))
            entries.append(dict(assignment=selector, mine_request=f"miner{i}/mine", request=f"miner{i}/open"))
            request = write(root / f"replay{i}", dict(slot=0, operation=dict(stage="replay")))
            replay.append(dict(command="follow-paid-claim", request=request,
                               assignment="successor-of:" + "e"*128 if i else selector))
        series = write(root / "jobs", dict(genesis="a"*128, assignments=entries))
        (root / "outbox").mkdir()
        miner = dict(command="mine-paid-series", manifest=series, modelIds=[model, model], outbox=str(root / "outbox"))
        self.plan = dict(session="trial", sourceCommit="1"*40, genesis="a"*128,
                         nodeBinary=write(root / "node", "node"), workerBinary=write(root / "cli", "cli"),
                         topology=write(root / "topology", self.topology), manifestSha256=wire["sha256"],
                         releaseProfileSha256=econ["sha256"], consensusParamsId="b"*64, consensusScheduleId="c"*64,
                         clock={"mode": "wall"}, workers=[miner, *replay, self.follower("one"), self.follower("two")])
        write(self.base, self.plan)

    def follower(self, name, limit=3):
        authority = dict(session_max_requests=limit, max_requests=2)
        request = write(self.root / name, dict(operation=dict(stage="award", source_authority=authority)))
        return dict(command="follow-paid-claim", request=request,
                    assignment="successor-of:" + "e"*128 if name == "two" else "d"*128)

    def init(self, **kwargs):
        return short.init(self.base, self.out, self.reader, **kwargs)

    def eligible_series(self, decision="f"*128):
        jobs = self.root/"jobs"
        series = json.loads(jobs.read_bytes())
        series["assignments"][1]["assignment"] = dict(eligible_after="e"*128, accepted=decision, max_hops=6)
        self.plan["workers"][0]["manifest"] = write(jobs, series)
        for worker in (self.plan["workers"][2], self.plan["workers"][4]):
            worker["assignment"] = f"eligible-after:{'e'*128}:{decision}:6"
        write(self.base, self.plan)

    def test_eligible_series_keeps_origin_and_uses_short_native_directory(self):
        from tb1_selected_series import targets
        self.eligible_series()
        self.init()
        launch = json.loads(self.launch.read_bytes())
        first, second = targets(launch, fresh=True)
        self.assertEqual(first["firstAuthority"], "e"*128)
        self.assertEqual(first["firstAuthority"], second["predecessor"])
        self.assertEqual(Path(second["binding"]).parent.name, "eligible-after-" + "e"*128 + "-6")
        Path(second["binding"]).parent.mkdir()
        with self.assertRaisesRegex(ValueError, "previous paid assignment"):
            targets(launch, fresh=True)

    def test_eligible_series_must_name_both_original_decisions(self):
        self.eligible_series("a"*128)
        with self.assertRaisesRegex(ValueError, "original YES"):
            self.init()
        self.assertFalse(self.out.exists())
        self.eligible_series()
        write(self.root/"miner1"/"open", dict(accepted="b"*128))
        with self.assertRaisesRegex(ValueError, "approved decision"):
            self.init()
        self.assertFalse(self.out.exists())

    def test_only_prepares_plan(self):
        original = self.base.read_bytes()
        with patch("subprocess.Popen", side_effect=AssertionError("unexpected process")):
            report = self.init()
        self.assertEqual(self.base.read_bytes(), original)
        self.assertEqual(len(report["groups"]["NOT_RUN"]), 46)
        self.assertEqual(len(report["tb1"]["NOT_RUN"]), 6)
        self.assertFalse(report["allReportedPass"] or report["activationAuthorized"])
        launch = json.loads(self.launch.read_bytes())
        spec = dict(selectedSeries=True, preparationSeconds=3000, sessionSeconds=7200,
                    dedicatedEstimateSompi=5554025, reader=pin(self.reader))
        from tb1_selected_series import targets, target_digest
        self.assertEqual(launch, dict(self.plan, firstPaidFinal=spec, selectedInputsSha256=target_digest(targets(launch))))
        ledger = json.loads(self.ledger.read_bytes())
        self.assertEqual(ledger["sourceManifestSha256"], pin(self.base)["sha256"])
        digest = pin(self.launch)["sha256"]
        self.assertEqual(ledger["launchSha256"], digest)
        self.assertIn(digest, ledger["profile"])
        for row in ledger["cases"] + ledger["tb1"]:
            owner, = [s for s in ledger["suites"].values() if row["id"] in s["cases"]]
            self.assertIn(owner["file"], row["plan"])
            self.assertIn(short.ENTRY[row["id"]], row["plan"])
            if row["id"] in short.SHORT_GAPS:
                self.assertTrue(row["result"] and row["next"])
        self.assertEqual(tb1_session.ready_for_launch(self.ledger, launch, launch_digest=digest), report)
        with self.assertRaises(FileExistsError):
            self.init()

    def test_changed_indirect_miner_authority_rejected(self):
        from tb1_selected_series import targets
        self.init()
        plan = json.loads(self.launch.read_bytes())
        write(self.root/"miner1"/"mine", dict(slot=0, operation=dict(stage="mine", changed=True)))
        with self.assertRaisesRegex(ValueError, "changed short series inputs"):
            targets(plan, fresh=True)

    def test_session_binding(self):
        with self.assertRaises(ValueError):
            self.init(session="different")
        del self.plan["session"]
        write(self.base, self.plan)
        with self.assertRaises(ValueError):
            self.init()
        self.assertEqual(self.init(session="short")["session"], "short")

    def test_rejects_scope_changes_before_writing(self):
        miners = self.plan["workers"][:1]
        four = write(self.root / "four", dict(self.topology, node=self.topology["node"][:4]))
        for change in (dict(firstPaidFinal={}), dict(longRunLimits={}), dict(clock={"mode": "accelerated"}),
                       dict(genesis=short.GENESIS), dict(network="testnet-12"), dict(topology=four),
                       dict(workers=miners + [self.follower("large", 4)]),
                       dict(workers=self.plan["workers"] + [self.follower("different", 2)]),
                       dict(workers=[dict(miners[0], modelIds=["0"*128]*2), *self.plan["workers"][1:]]),
                       dict(workerBinary=dict(self.plan["workerBinary"], sha256="c"*64))):
            with self.subTest(change=change):
                write(self.base, dict(self.plan, **change))
                with self.assertRaises(ValueError):
                    self.init()
                self.assertFalse(self.out.exists())

    def test_previous_worker_journal_blocks_fresh_plan(self):
        (self.root / "miner0" / "original-old.jsonl").write_bytes(b"prior session")
        with self.assertRaises(ValueError):
            self.init()
        self.assertFalse(self.out.exists())

    def test_interrupt_preserves_inputs_and_closes_all_rows(self):
        self.init()
        raw = self.ledger.read_bytes()
        report = short.interrupt(self.ledger, reason="capacity", resume="new session")
        self.assertFalse(report["allReportedPass"])
        self.assertEqual(self.ledger.read_bytes(), raw)
        closed = self.out / "interrupted.json"
        self.assertEqual(report, tb1_session.audit(closed, close=True))
        data = json.loads(closed.read_bytes())
        self.assertEqual(data["interruption"]["launchSha256"], pin(self.launch)["sha256"])
        self.assertNotIn("launchSha256", data)
        for row in data["cases"] + data["tb1"]:
            self.assertEqual(row["status"], "NOT_RUN")
            self.assertIn("capacity", row["result"])
            self.assertIn("new session", row["next"])
        with self.assertRaises(FileExistsError):
            short.interrupt(self.ledger, reason="duplicate", resume="retry")

    def test_manual_intervention_preserves_original_evidence_only(self):
        self.init()
        data = json.loads(self.ledger.read_bytes())
        source = write(self.out / "original", "data")
        source["path"] = "original"
        receipt = {k: data[k] for k in ("session", "profile", "commit", "binarySha256")}
        receipt.update(case="A01", ordinary=True, sources=[source], accelerated=False, manualIntervention=False,
                       simulated=False, forcedWinner=False, deadlinesChanged=False, signatureBypass=False)
        record = write(self.out / "receipt", receipt)
        record["path"] = "receipt"
        data["cases"][0].update(status="PASS", result="observed", evidence=[source, record], receipt="receipt")
        write(self.ledger, data)
        report = short.interrupt(self.ledger, reason="manual", resume="fresh run", manual=True)
        self.assertEqual(report["groups"]["BLOCKED"], ["A01"])
        closed = json.loads((self.out / "interrupted.json").read_bytes())
        row = closed["cases"][0]
        self.assertEqual(row["previousStatus"], "PASS")
        self.assertEqual(row["evidence"], [source, record])
        self.assertTrue(closed["interruption"]["manualIntervention"])
        self.assertEqual(json.loads(self.ledger.read_bytes()), data)

    def test_no_closure_without_reason_or_matching_launch(self):
        self.init()
        with self.assertRaises(ValueError):
            short.interrupt(self.ledger, reason=" ", resume="retry")
        self.launch.write_bytes(self.launch.read_bytes() + b" ")
        with self.assertRaises(ValueError):
            short.interrupt(self.ledger, reason="stopped", resume="retry")
        self.assertFalse((self.out / "interrupted.json").exists())


if __name__ == "__main__":
    unittest.main()
