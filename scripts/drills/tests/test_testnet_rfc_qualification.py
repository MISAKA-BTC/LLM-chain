"""Synthetic qualification evidence only; these tests do not certify any network."""
from argparse import Namespace
from datetime import datetime, timezone
import json
from pathlib import Path
import tempfile
import unittest
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet_rfc_qualification as q


class QualificationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.ident = "1" * 128
        self.nodes = [dict(name=f"node{i}", p2pId=f"peer{i}", host="127.0.0.1", port=i+1000, serverVersion="test")
                      for i in range(4)]
        self.cfg = dict(schema="misaka-testnet-qualification-v1", runId="fixture", sampleSeconds=600,
                        network=dict(name="testnet-12", genesis=self.ident, params="a"*64, schedule="b"*64,
                                     minimalActivation=self.ident, publicP2Activation="2"*128),
                        candidateNodeSha256="e"*64, nodes=self.nodes, source=dict(path=str(q.ROOT),
                        fullCommit="f"*40, wrpcClientSha256="a"*64))
        self.profile = self.store("profile.json", self.cfg)["sha256"]
        self.doc = dict(schema="misaka-testnet-reviewed-evidence-v1", run="fixture", profile=self.profile)

    def store(self, name, data):
        p = self.root / name
        p.write_text(json.dumps(data))
        return dict(path=name, sha256=q.file_digest(p))

    def evaluate(self):
        ref = self.store("review.json", self.doc)
        args = Namespace(review=self.root / "review.json", review_sha256=ref["sha256"], profile_sha256=self.profile)
        return q.assess(args, self.cfg)

    def group(self, name):
        evidence = {k: self.store(k + ".json", {"synthetic": k}) for k in q.REVIEWS[name]}
        return dict(decision="accepted", reviewer="offline fixture reviewer", evidence=evidence)

    def captured(self, name, state):
        state.update(claim=self.ident, original=dict(block=self.ident, minerOperator=self.ident, work=self.ident))
        data = dict(schema="misaka-public-claim-readback-v1", run="fixture", profile=self.profile, claim=self.ident,
                    block=self.ident, observedPoints=[dict(block=self.ident, root=self.ident)] * 4,
                    peers=[n["p2pId"] for n in self.nodes], state=state)
        return self.store(name, data)

    def test_profile_pins_network(self):
        self.assertEqual(q.profile(self.root / "profile.json", self.profile), self.cfg)
        for wrong_network in ("devnet-1", "testnet-13"):
            self.cfg["network"]["name"] = wrong_network
            ref = self.store("profile.json", self.cfg)
            for sha in (self.profile, ref["sha256"]):
                with self.assertRaises(ValueError):
                    q.profile(self.root / "profile.json", sha)

    def test_public_migration_requires_the_reviewed_parent_and_native_activation(self):
        from types import SimpleNamespace
        network = self.cfg["network"]
        predecessor = dict(version=2, genesis=self.ident, activationId=network["publicP2Activation"])
        minimal = dict(priorPublicActivationId=predecessor["activationId"], activationId=self.ident, activationDaa=12)
        view = dict(publicActivation=predecessor, publicMinimalActivation=minimal, genesis=self.ident)
        state = dict(nativeMinimalActivation=self.ident, configuredMinimalActivation=self.ident, selectedDaa="12")
        rpc = SimpleNamespace(clients=list(range(4)), states=[dict(state) for _ in range(4)],
                              call=lambda *args: dict(available=True, found=True, viewJson=json.dumps(view)))
        q.public_migration(self.cfg, rpc)
        for target, key, wrong in ((predecessor, "version", 1), (minimal, "priorPublicActivationId", self.ident),
                                   (rpc.states[-1], "selectedDaa", "11"), (rpc.states[0], "nativeMinimalActivation", None)):
            old = target[key]
            target[key] = wrong
            with self.assertRaises(ValueError):
                q.public_migration(self.cfg, rpc)
            target[key] = old

    def test_empty_dossier_keeps_all_subjects_pending(self):
        result = self.evaluate()
        self.assertFalse(result["complete"])
        self.assertEqual(len(result["results"]), 6)
        self.assertTrue(all(r["status"] == "NOT_ESTABLISHED" for r in result["results"].values()))

    def approval(self):
        return dict(id=self.ident, work=self.ident, operators=[c * 128 for c in "123"],
                    allocations=[c * 128 for c in "45"], approvalIds=[c * 128 for c in "67"])

    def test_reviewed_operators_must_be_distinct_actual_managers(self):
        g = self.group("independence")
        approval = self.approval()
        actors = dict(zip(approval["operators"], ("one", "two", "three")))
        state = dict(dualApproval=approval, reviews=[
            dict(role=r, acceptedReplayRowPresent=True, allocation=dict(id=identifier, selectedCandidate=a),
                 selectedReviewer=dict(operator=a, controlGroup=a, panel=a))
            for r,a,identifier in zip(("G14","GateC"), approval["operators"][1:], approval["allocations"])])
        state["candidateSet"] = {"id": self.ident}
        for row, draw_id in zip(state["reviews"], approval["allocations"]):
            draw = dict(role=row["role"], candidateSet=self.ident, round=draw_id,
                        certificate=draw_id, commitment=draw_id)
            row["randomness"] = draw
            row["allocation"].update(candidateSet=self.ident, randomness=draw.copy())
        g.update(actualControllers=actors, claim=self.ident, claimReadback=self.captured("claim", state))
        self.doc["independence"] = g
        self.assertEqual(self.evaluate()["results"]["independence"]["status"], "PASS")
        state["reviews"][1]["allocation"]["id"] = approval["allocations"][0]
        g["claimReadback"] = self.captured("claim", state)
        self.assertEqual(self.evaluate()["results"]["independence"]["status"], "NOT_ESTABLISHED")
        state["reviews"][1]["allocation"]["id"] = approval["allocations"][1]
        g["claimReadback"] = self.captured("claim", state)
        first, second = state["reviews"]
        for field in ("round", "certificate"):
            with self.subTest(reused=field):
                old = second["randomness"][field]
                second["randomness"][field] = second["allocation"]["randomness"][field] = first["randomness"][field]
                g["claimReadback"] = self.captured("claim", state)
                self.assertEqual(self.evaluate()["results"]["independence"]["status"], "NOT_ESTABLISHED")
                second["randomness"][field] = second["allocation"]["randomness"][field] = old
        g["claimReadback"] = self.captured("claim", state)
        actors[approval["operators"][2]] = "two"
        self.assertEqual(self.evaluate()["results"]["independence"]["status"], "NOT_ESTABLISHED")

    def test_refutation_preserves_original_clock_and_third_party(self):
        g = self.group("publicRefutation")
        approval = self.approval()
        actors = dict(zip(approval["operators"], ("one", "two", "three")))
        window = dict(claim=self.ident, openedMs="1", closedMs="21600001", originalBlock=self.ident, approval=self.ident, supply=self.ident)
        terminal = dict(claim=self.ident, closedMs=21600001, kind="ClosedRefuted", version=2, block=self.ident)
        state = dict(dualApproval=approval, publicWindow=window, courtTerminal=terminal)
        self.doc["publicRefutation"] = g
        def status():
            g.update(claim=self.ident, claimReadback=self.captured("claim", state), partyControllers=actors)
            return self.evaluate()["results"]["publicRefutation"]["status"]
        g["filerController"] = "external"
        self.assertEqual(status(), "PASS")
        parties = approval["operators"]
        approval["operators"], saved = [], dict(actors)
        actors.clear()
        self.assertEqual(status(), "NOT_ESTABLISHED")
        approval["operators"] = parties
        actors.update(saved)
        g["filerController"] = " one "
        self.assertEqual(status(), "NOT_ESTABLISHED")
        g["filerController"] = "one"
        self.assertEqual(status(), "NOT_ESTABLISHED")
        g["filerController"] = "external"
        window["closedMs"] = "2"
        self.assertEqual(status(), "NOT_ESTABLISHED")
        window["closedMs"] = "21600001"
        terminal["kind"] = "ClosedUnresolved"
        self.assertEqual(status(), "NOT_ESTABLISHED")

    def test_actual_cycle_coverage_across_handover_and_window_boundary(self):
        reducer = q.module("qualification_timing", q.CONTROLLER / "timing/timing_analysis_v3.py")
        scale = 10**9
        window = dict(start_monotonic_ns=0, end_monotonic_ns=3600 * scale, monotonic_domain="worker",
                      start_utc="2026-01-01T00:00:00Z")
        def check(points):
            rows = [dict(first_actual_start=dict(timestamp_basis="occurrence", monotonic_domain="worker",
                                                 monotonic_ns=t * scale)) for t in points]
            q.check_cycle_window(reducer, window, rows)
        check([0, 600, 1200, 1800, 2400, 3000])
        check([0, 300, 600, 1800, 2400, 3000])
        check([700, 1900])
        with self.assertRaisesRegex(ValueError, "insufficient"):
            check([700])
        with self.assertRaisesRegex(ValueError, "outside"):
            check([600, 1200, 1800, 2400, 3000, 3600])

    def test_bounded_cycle_start_uses_occurrence_interval(self):
        reducer = q.module("qualification_timing", q.CONTROLLER / "timing/timing_analysis_v3.py")
        window = dict(start_monotonic_ns=0, end_monotonic_ns=3600 * 10**9, monotonic_domain="worker",
                      start_utc="2026-01-01T00:00:00Z")
        rows = [dict(first_actual_start=dict(timestamp_basis="bounded_occurrence", monotonic_domain="worker",
                                             monotonic_lower_ns=t*10**9, monotonic_upper_ns=t*10**9))
                for t in range(0, 3600, 600)]
        rows[-1]["first_actual_start"] = dict(timestamp_basis="occurrence", monotonic_domain="peer",
                                               utc="2026-01-01T00:50:00Z")
        q.check_cycle_window(reducer, window, rows)
        rows[2]["first_actual_start"]["monotonic_upper_ns"] += 1
        q.check_cycle_window(reducer, window, rows)
        rows[2]["first_actual_start"]["monotonic_upper_ns"] = window["end_monotonic_ns"]
        with self.assertRaisesRegex(ValueError, "outside"):
            q.check_cycle_window(reducer, window, rows)

    def test_missing_or_tampered_evidence(self):
        g = self.group("independence")
        (self.root / g["evidence"]["custodyAndControl"]["path"]).write_text("changed")
        with self.assertRaisesRegex(ValueError, "evidence changed"):
            q.review(g, q.REVIEWS["independence"], self.root)
        with self.assertRaisesRegex(ValueError, "relative evidence"):
            q.pin(self.root, {"path": "../other", "sha256": self.profile})

    def test_win_on_window_boundary_has_one_classification(self):
        from types import SimpleNamespace
        win = dict(kind="natural_win", claim_id=self.ident, native_block=self.ident, in_window=True)
        span = ["clock", 1, 1]
        reducer = SimpleNamespace(select_events=lambda inputs, issues: ([win], None), bounds=lambda event: span)
        inputs = dict(window=dict(monotonic_domain="clock", start_monotonic_ns=1, end_monotonic_ns=2))
        q.check_win_positions(reducer, inputs)
        win["in_window"] = False
        with self.assertRaises(ValueError):
            q.check_win_positions(reducer, inputs)
        span[1:] = [2, 2]
        q.check_win_positions(reducer, inputs)
        win["in_window"] = True
        with self.assertRaises(ValueError):
            q.check_win_positions(reducer, inputs)

    def test_inference_intervals_never_bridge_a_restart_a_missing_cycle_or_another_miner(self):
        reducer = q.module("qualification_timing", q.CONTROLLER / "timing/timing_analysis_v3.py")
        scale = 10**9
        window = dict(start_monotonic_ns=0, end_monotonic_ns=3600*scale, monotonic_domain="worker")
        def pair(i, when, **fields):
            scope = dict(node_id="n", stream_id="stream", job_id=str(i), cycle=i, boot_id="one",
                         run_id="fixture", lease_id="lease", generation="g", timestamp_basis="occurrence",
                         monotonic_domain="worker")
            scope.update(fields)
            return [dict(scope, kind=kind, monotonic_ns=(when+offset)*scale)
                    for offset, kind in enumerate(("job_started", "inference_started"))]
        first = pair(1, 10)
        other = pair(2, 1400)
        unavailable = [dict(e, monotonic_domain="std::Instant/boot/unavailable/process/a") for e in first + other]
        with self.assertRaisesRegex(ValueError, "boot unavailable"):
            q.inference_intervals(reducer, window, unavailable)
        native = [dict(e, monotonic_domain="std::Instant/boot/one/process/a") for e in first + other]
        for event in native:
            del event["boot_id"]
        local = dict(window, monotonic_domain=native[0]["monotonic_domain"],
                     start_utc="2026-01-01T00:00:00Z", end_utc="2026-01-01T01:00:00Z")
        self.assertEqual(q.inference_intervals(reducer, local, native)["max"], 1390)
        for event in native[2:]:
            event.update(monotonic_domain="std::Instant/boot/one/process/b", utc="2026-01-01T00:23:21Z")
        with self.assertRaisesRegex(ValueError, "missing consecutive"):
            q.inference_intervals(reducer, local, native)
        retry = dict(first[1], monotonic_ns=200*scale)
        actual = q.inference_intervals(reducer, window, [retry] + first + other)
        self.assertEqual((actual["count"], actual["max"]), (1, 1390))
        partial = q.inference_intervals(reducer, window, first + other + [pair(3, 2500)[0]])
        self.assertEqual((partial["count"], partial["jobsWithoutStart"]), (1, 1))
        for later in (pair(2, 20, boot_id="two"), pair(2, 20, node_id="m"), pair(3, 20),
                      pair(2, 5), pair(2, 3599), [other[0], dict(other[1], generation="g2")],
                      [other[0], dict(other[1], timestamp_basis="first_seen")]):
            with self.subTest(later=later), self.assertRaisesRegex(ValueError, "inference"):
                q.inference_intervals(reducer, window, first + later)

    def test_day_horizon_reduces_full_interval_and_rejects_manual_intervention(self):
        self.check_observed_horizon(24, 120)

    def test_week_horizon_needs_complete_coverage_without_a_converted_start_quota(self):
        self.check_observed_horizon(168, 840)

    def check_observed_horizon(self, hours, opportunities):
        horizon = f"unattended{hours}"
        # Exercise the production timing reducer and the collector's scheduling on a synthetic clock.
        from datetime import timedelta
        from unittest.mock import patch
        sys.path.insert(0, str(q.CONTROLLER / "timing"))
        import test_timing_analysis as fixture
        timing = fixture.fixture()
        self.cfg["runId"] = timing["run_id"]
        self.doc["run"] = timing["run_id"]
        for n, name in zip(self.nodes, fixture.NODES):
            n["name"] = name
        timing["evidence_kind"] = "live"  # exercise the reader under synthetic test custody
        for e in timing["events"]:
            if e.get("claim_id"):
                e["claim_id"] = q.digest(e["claim_id"].encode()) * 2
            if e.get("native_block"):
                e["native_block"] = q.digest(e["native_block"].encode()) * 2
        # The full window is observed. Its actual starts are more than ten minutes apart.
        for i in range(4, opportunities):
            timing["schedule"].append(dict(stream_id="miner", cycle=i, lease_id="lease-g1", generation="g1"))
            for kind, delta in (("job_started", 0), ("inference_started", 1), ("inference_finished", 2)):
                timing["events"].append(fixture.make_event(kind, f"job{i}/{kind}", i*720+delta, i, f"job{i}"))
        timing["window"].update(end_utc=(fixture.UTC0+timedelta(hours=hours)).isoformat(), end_monotonic_ns=hours*3600*10**9,
                                native_end_ms=fixture.ORIGIN+hours*3600*1000)
        for e in timing["events"]:
            e["boot_id"] = "boot-A"
        group = self.group(horizon)
        self.doc[horizon] = group
        for k in group["evidence"]:
            receipt = dict(run=self.cfg["runId"], profile=self.profile, complete=True, manualActions=[],
                           startUtc=timing["window"]["start_utc"], endUtc=timing["window"]["end_utc"],
                           sourceCommit=self.cfg["source"]["fullCommit"],
                           nodeSha256ByPeer={n["p2pId"]:self.cfg["candidateNodeSha256"] for n in self.nodes})
            group["evidence"][k] = self.store(k, receipt)
        rows = [dict(node=n["name"], peer=n["p2pId"], role=self.ident, leases=[self.ident],
                     root=self.ident, block=self.ident) for n in self.nodes]
        class Clock:
            t = 0
            def sleep(self, seconds):
                self.t += round(seconds*10**9)
            def monotonic_ns(self):
                return self.t
            def now(self, tz):
                return fixture.UTC0 + timedelta(seconds=self.t/10**9)
        clock = Clock()
        capture = self.root / "samples"
        args = Namespace(hours=hours, output=capture, profile_sha256=self.profile)
        with patch.object(q, "time", clock), patch.object(q, "datetime", clock), patch.object(q, "connection", return_value=(None,None)), patch.object(q, "sample", side_effect=lambda *a: self.progress(rows, clock.t // 10**9)):
            q.collect(args, self.cfg)
        group["samples"] = dict(path=capture.name, sha256=q.file_digest(capture))
        group["timingInput"] = self.store("events",timing)
        coverage = dict(startUtc=timing["window"]["start_utc"], endUtc=timing["window"]["end_utc"],
                        running=True, scheduleComplete=True)
        receipt.update(timingInputSha256=group["timingInput"]["sha256"], workerCoverage=[coverage])
        key = "deploymentAndCollectorCoverage"
        group["evidence"][key] = self.store(key, receipt)
        output=self.evaluate()["results"][horizon]
        self.assertEqual(output["status"], "PASS", output)
        self.assertEqual(output["observation"]["opportunities"], opportunities)
        self.assertGreater(output["observation"]["cycleIntervalsSeconds"]["max"], 600)
        actual = output["observation"]["inferenceIntervalsSeconds"]
        self.assertEqual(actual["count"], opportunities - 1)
        self.assertEqual(actual["max"], 1079)
        self.assertEqual((actual["jobsWithStart"], actual["jobsWithoutStart"]), (opportunities+1, 0))
        # Worker coverage and job starts alone cannot supply actual inference timestamps.
        stripped = dict(timing, events=[e for e in timing["events"] if not e["kind"].startswith("inference_")])
        original_input = group["timingInput"]
        group["timingInput"] = self.store("jobs-only", stripped)
        group["evidence"][key] = self.store(key, dict(receipt, timingInputSha256=group["timingInput"]["sha256"]))
        incomplete_run = self.evaluate()["results"][horizon]
        self.assertEqual(incomplete_run["status"], "NOT_ESTABLISHED")
        self.assertIn("inference", incomplete_run["reason"])
        group["timingInput"] = original_input
        group["evidence"][key] = self.store(key, receipt)
        for incomplete in ([], [dict(coverage, endUtc=(fixture.UTC0+timedelta(minutes=30)).isoformat())],
                           [dict(coverage, running=False)], [dict(coverage, scheduleComplete=False)],
                           [dict(coverage, endUtc=(fixture.UTC0+timedelta(hours=1)).isoformat()),
                            dict(coverage, startUtc=(fixture.UTC0+timedelta(hours=2)).isoformat())]):
            group["evidence"][key] = self.store(key, dict(receipt, workerCoverage=incomplete))
            partial = self.evaluate()["results"][horizon]
            self.assertEqual(partial["status"], "NOT_ESTABLISHED")
            self.assertIn("worker", partial["reason"])
        group["evidence"][key] = self.store(key, receipt)
        # Workers ran one second before the native collector. The remaining
        # overlap spans the requested duration, but the reported rate includes that first second.
        for endpoint, missed in (("start_utc", fixture.UTC0 - timedelta(seconds=1)),
                                 ("end_utc", fixture.UTC0 + timedelta(hours=hours, seconds=601))):
            original = timing["window"][endpoint]
            timing["window"][endpoint] = missed.isoformat()
            for key in group["evidence"]:
                record = dict(receipt, startUtc=timing["window"]["start_utc"], endUtc=timing["window"]["end_utc"])
                group["evidence"][key] = self.store(key, record)
            group["timingInput"] = self.store("partly-observed", timing)
            partial = self.evaluate()["results"][horizon]
            with self.subTest(endpoint=endpoint):
                self.assertEqual(partial["status"], "NOT_ESTABLISHED")
                self.assertIn("native observations", partial["reason"])
            timing["window"][endpoint] = original
        selected = next(e for e in timing["events"] if e["kind"] == "natural_win")
        for event in timing["events"]:
            if event["kind"] == "natural_win" and event["claim_id"] == selected["claim_id"]:
                event["in_window"] = False
        group["timingInput"] = self.store("out-of-window", timing)
        key = "deploymentAndCollectorCoverage"
        self.assertIn("another observation", self.evaluate()["results"][horizon]["reason"])
        group["evidence"][key] = self.store(key, dict(receipt, timingInputSha256=group["timingInput"]["sha256"]))
        self.assertEqual(self.evaluate()["results"][horizon]["status"], "NOT_ESTABLISHED")
        group["evidence"][key] = self.store(key, receipt)
        group["timingInput"] = dict(path="events", sha256=q.file_digest(self.root / "events"))
        self.assertEqual(self.evaluate()["results"][horizon]["status"], "PASS")
        receipt["manualActions"] = ["topup"]
        group["evidence"]["fundingJournal"] = self.store("fundingJournal", receipt)
        manual = self.evaluate()["results"][horizon]
        self.assertEqual(manual["status"], "NOT_ESTABLISHED")
        self.assertIn("manual intervention", manual["reason"])

    def progress(self, rows, point):
        return [dict(row, block=f"{point+1:0128x}", blue=point, daa=point, nativeMs=point*1000) for row in rows]

    def test_settlement_requires_the_same_final_and_consumed_work(self):
        x = self.ident
        quote = dict(claim=x, fee_finalization=x)
        proof = dict(version=1, complete=True, monetaryConsumptionChecked=True, claim=x, ownWork=x,
                     finalId=x, finalBlock=x, finalSubject=x, selectedParent=x)
        weight = (3).to_bytes(64, "little").hex()
        row = dict(work="a"*128, attempt=x, certificate=x, originalBlock=x, acceptedBlock=x,
                   executionAnchor=x, weightLittleEndianHex=weight, acceptedDaa="42")
        proof.update(confirmations=[row], count=1, depth=1, ownCertificate=x,
                     totalWorkLittleEndianHex=weight, issuanceDaa="42")
        state = dict(original=dict(work=x,reservation=x, block=x), ownCertification=dict(certificate=x, originalBlock=x),
                     courtTerminal=dict(kind="ClosedVerified", claim=x),
                     nativeFinal=dict(id=x,block=x,subject=x,work=x,claim=x), retainedSourceConfirmation=proof,
                     actualIssuance=dict(quote=quote, source=x, work=x, reservation=x),
                     finalizedEconomics=quote, feeFinalization=dict(id=x))
        q.check_issuance(state,x)
        for field, wrong in (("claim","2"*128),("monetaryConsumptionChecked",False),("selectedParent","3"*128),
                             ("confirmations", []), ("ownCertificate", "4"*128), ("depth", 2),
                             ("count", 2), ("totalWorkLittleEndianHex", (4).to_bytes(64, "little").hex()),
                             ("issuanceDaa", "41"), ("confirmations", [dict(row, work=x)])):
            with self.subTest(field=field):
                previous = proof[field]
                proof[field] = wrong
                with self.assertRaises(ValueError):
                    q.check_issuance(state,x)
                proof[field] = previous

        proof.update(count=2, totalWorkLittleEndianHex=(6).to_bytes(64, "little").hex())
        for repeated in ("work", "attempt"):
            second = dict(row, work="b"*128, attempt="c"*128)
            second[repeated] = row[repeated]
            proof["confirmations"] = [row, second]
            with self.subTest(repeated=repeated), self.assertRaises(ValueError):
                q.check_issuance(state, x)

    def test_native_coverage_rejects_gaps_errors_and_short_windows(self):
        path = self.root / "samples"
        records = []
        for slot in range(146):
            timestamp = slot * 600
            rows = [dict(node=n["name"], peer=n["p2pId"], role=self.ident, leases=[self.ident],
                         block=self.ident, root=self.ident) for n in self.nodes]
            records.append(dict(hours=24, slot=slot, schema="misaka-testnet-sample-v1", run="fixture", profile=self.profile,
                                utc=datetime.fromtimestamp(timestamp, timezone.utc).isoformat(), monotonicNs=timestamp*10**9+3,
                                scheduledNs=timestamp*10**9, elapsedNs=3, nodes=self.progress(rows,timestamp)))
        def check(records):
            path.write_text("".join(json.dumps(r)+"\n" for r in records))
            return q.coverage(path, self.cfg, self.profile, 24)
        self.assertEqual(check(records)["samples"], 146)
        # Interior reorgs do not invalidate coverage when all four histories advance overall.
        self.assertEqual(check(records[:8]+[dict(records[8], nodes=records[3]["nodes"])]+records[9:])["samples"],146)
        for field in ("blue", "daa", "nativeMs", "block"):
            frozen = [dict(row, nodes=[dict(row["nodes"][0], **{field: records[0]["nodes"][0][field]}),
                                      *row["nodes"][1:]]) for row in records]
            with self.subTest(field=field), self.assertRaises(ValueError):
                check(frozen)
        for rows in (records[:-1], records[:4]+records[5:], [dict(records[0], error="timeout")] + records[1:],
                     [dict(records[0], nodes=records[0]["nodes"][:3])] + records[1:]):
            with self.assertRaises(ValueError):
                check(rows)


if __name__ == "__main__":
    unittest.main()
