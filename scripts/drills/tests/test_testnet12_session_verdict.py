"""Offline session checks using the ordinary stopped-miner fixture."""
import hashlib
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_testnet12_dag_miner as fixtures
from paid_inference_timing import match_paid_starts
from testnet12_session_verdict import assess, paired_evidence

h = fixtures.h


class RoleHistory(unittest.TestCase):
    def test_reconstruct_two_generations_and_reject_reused_or_changed_records(self):
        from copy import deepcopy
        import struct
        from testnet12_session_verdict import verify_role_history

        profile = dict(commonRoleReleaseV2=dict(descriptor=dict(activation_daa=41)))
        proposal = dict(validFromDaa=40, serviceUntilExclusive=64, evidenceUntilExclusive=70,
                        exposureSompi=80, rounds=dict(ROLE=dict(releaseFromDaa=60)))
        terms = dict(service_until_exclusive=90, evidence_until_exclusive=95, exposure_sompi=80)
        samples = {}
        for gen, accepted, service, deadline in (("initial", 41, 64, 70), ("successor", 60, 90, 95)):
            seats = [dict(seat=i, operator=h(i+1), bondTx=h(i+5), output=i, lot=accepted,
                          courtDebitSompi=0, openCases=[]) for i in range(4)]
            duty = b"".join(bytes.fromhex(s["operator"] + s["bondTx"]) + struct.pack("<I", s["output"])
                            for s in seats) + struct.pack("<3Q", service, deadline, 80)
            binding = hashlib.sha3_512(b"MISAKA/TB1/common-service-release/v2" + bytes.fromhex(h(accepted))
                                       + struct.pack("<5Q", *([accepted]*5)) + duty).hexdigest()
            for event, parent, daa in (("accepted", accepted, accepted), ("before", deadline-1, deadline),
                                       ("released", deadline, deadline)):
                held = event != "released"
                role = dict(assignment=h(accepted), acceptedBlock=h(accepted+1), binding=binding,
                            acceptedDaa=accepted, parentDaa=parent, exposureEachSompi=80,
                            serviceUntilExclusive=service, evidenceUntilExclusive=deadline,
                            liveLegacyAssignments=[], seats=[dict(s, held=held, heldSompi=80 if held else 0,
                                                                  releasedSompi=0 if held else 80) for s in seats])
                cp = dict(blue=parent*2, daa=daa, parent=h(parent+1))
                samples[gen+"-"+event] = (None, dict(role=role, fleet=dict(checkpoint=cp)))

        def verify(rows):
            verify_role_history(rows, Path("."), lambda p: proposal if p.name.startswith("proposal") else terms, profile)

        verify(samples)
        with self.assertRaises(ValueError):
            verify({k: samples[k.replace("successor", "initial")] for k in samples})
        profile["commonRoleReleaseV2"]["descriptor"]["activation_daa"] = 42
        with self.assertRaises(ValueError):
            verify(samples)
        profile["commonRoleReleaseV2"]["descriptor"]["activation_daa"] = 41
        for event, change in (("before", dict(heldSompi=76, courtDebitSompi=4)),
                              ("released", dict(held=0)), ("released", dict(openCases=[h(1)])),
                              ("released", dict(releasedSompi=79)), ("accepted", dict(lot=3))):
            rows = deepcopy(samples)
            rows["initial-"+event][1]["role"]["seats"][0].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify(rows)


class SessionVerdict(unittest.TestCase):
    interval = 600_000_000_000

    def setUp(self):
        self.worker = fixtures.MinerEvidence()
        self.worker.setUp()
        self.addCleanup(self.worker.doCleanups)
        self.worker.packet = {}
        phases, self.worker.events = self.worker.events, []
        evidence = dict(genesis=h(1))
        self.stages = dict(genesis=h(1), verified=True, missing=[], claims=[])
        for i, name in enumerate(('first', 'second')):
            custody = dict(custody='locked', spendable=False, awardDaa=100+i, awardBlue=300+i, fundedRewardSompi=8)
            a = evidence[name] = dict(execClose=h(5+i), slot=i, reservation=h(40+i), claim=h(50+i),
                                     attempt=str(i+1)*64, award=h(60+i), finalMarker=h(70+i), source=h(80+i),
                                     work=h(90+i), actor=h(100+i), approval=h(110+i), original=h(120+i),
                                     finalDaa=90+i, awardDaa=100+i, awardBlue=300+i, registrationBlue=200+i,
                                     economics=dict(coinbase=8, custody=custody))
            for j, phase in enumerate(phases):
                row = dict(phase, observation_seq=str(len(self.worker.events)+1), attempt_id=f'10-ab:{i+1}',
                           attempt_label=a['attempt'], job_id=a['reservation'], execution_anchor=a['execClose'],
                           exec_slot=str(i), canonical_attempt=None,
                           host_monotonic_ns=str(i*self.interval+int(phase['host_monotonic_ns'])))
                if j == 2:
                    row.update(details=dict(qualified=True), claim_id=a['claim'])
                self.worker.events.append(row)
            common = dict(claim=a['claim'], originalBlock=a['original'], slot=i)
            receipts = dict(
                replay=dict(common, actor=a['actor'], workerActor=a['actor'], approvalBlock=a['approval'],
                            outcome='g14_approved', packetPresent=True),
                final=dict(common, finalDaa=a['finalDaa'], approvalBlock=a['approval'],
                           outcome='public_final', finalMarker=a['finalMarker']),
                award=dict(common, outcome='palw_awarded', awardBlock=a['award'], finalMarker=a['finalMarker'],
                           reservation=a['reservation'], sourceBlock=a['source'], work=a['work'], execClose=a['execClose']))
            self.stages['claims'].append(dict(common, receipts=receipts, rewardLockedAtOverlap=True, rewardCustody=custody))
        self.worker.collect()
        self.workers = self.worker.root/'ordinary-workers'
        self.workers.mkdir()
        for path in list(self.worker.root.iterdir()):
            if path != self.workers:
                path.rename(self.workers/path.name)
        raw = (self.workers/self.worker.log).read_bytes()
        timing = match_paid_starts(self.worker.events, evidence, 'accelerated')
        timing['telemetryFiles'] = [dict(path=self.worker.log, observedBytes=len(raw), lastSequence=6,
                                         prefixSha256=hashlib.sha256(raw).hexdigest())]
        self.report = dict(outcome='four_node_award_overlap', clockMode='accelerated', timingSourceCommit='e'*40,
                           evidence=evidence, paidInferenceTiming=timing, observationNodeIndexes=list(range(4)),
                           peers=[dict(node=str(i)) for i in range(4)], wallClockQualification=False)
        self.cadence = dict(clock='CLOCK_MONOTONIC', bootId='boot', targetSeconds=600, firstInferenceStartNs=1,
                            secondInferenceStartNs=self.interval+1, intervalNs=self.interval, accepted=True)
        self.completed = dict(genesis=h(1), sourceCommit='e'*40, freshClaims=2, clockMode='accelerated',
                              realWallClockNetworkQualification=False, inferenceTiming=timing, acceptancePassed=True,
                              unassistedSuccessfulRuns=1, status='TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED')

    def run_assessment(self, required_policy=None):
        root = self.worker.root
        summary = root/'review/role-observer/summary.json'
        summary.parent.mkdir(parents=True, exist_ok=True)
        summary.write_text('{"status":"TWO_GENERATIONS_OBSERVED"}')
        digest = lambda path: hashlib.sha256(path.read_bytes()).hexdigest()
        self.worker.write('ordinary-workers/award-report.json', self.report)
        self.worker.write('ordinary-workers/claim-stage-evidence.json', self.stages)
        self.worker.write('ordinary-workers/cadence-verdict.json', self.cadence)
        self.worker.write('retained-obligations.json', {})
        for key, path in [('awardReport', self.workers/'award-report.json'), ('obligations', root/'retained-obligations.json')]:
            self.completed[key] = dict(path=str(path), sha256=digest(path))
        self.worker.write('completed.json', self.completed)
        return assess(SimpleNamespace(COMMIT='e'*40, SESSION=root, read=lambda p: json.loads(p.read_bytes()), digest=digest,
                                      REQUIRED_SETTLEMENT_POLICY=required_policy, closure=lambda: (dict(genesis=h(1)), root),
                                      snapshots=lambda _: ({i: (summary, None) for i in range(6)}, [])))

    def test_stop_survives_complete_evidence(self):
        (self.worker.root / "STOP").touch()
        with self.assertRaisesRegex(ValueError, "STOP"):
            self.run_assessment()

    def test_dangling_stop_is_not_missing(self):
        (self.worker.root / "STOP").symlink_to("missing")
        with self.assertRaisesRegex(ValueError, "STOP"):
            self.run_assessment()

    def test_stop_during_final_artifact_check(self):
        from unittest.mock import patch

        from testnet12_dag_miner import stopped_miners

        def late_stop(workers):
            result = stopped_miners(workers)
            (self.worker.root / "STOP").touch()
            return result

        with patch("testnet12_dag_miner.stopped_miners", side_effect=late_stop):
            with self.assertRaisesRegex(ValueError, "STOP"):
                self.run_assessment()

    def test_new_profile_cannot_drop_all_settlement_files(self):
        with self.assertRaisesRegex(ValueError, 'missing or changed settlement policy'):
            self.run_assessment(required_policy="two-job-v1")
        self.report['timingProfile'] = dict(settlementPolicy='two-job-v1')
        with self.assertRaisesRegex(ValueError, 'missing or truncated settlement'):
            self.run_assessment()

    def test_legacy_report_needs_original_telemetry(self):
        self.assertTrue(self.run_assessment()['verified'])
        timing = self.report['paidInferenceTiming']
        timing.pop('nodeId')
        for job in timing['jobs']:
            job.pop('execClose')
        self.assertTrue(self.run_assessment()['verified'])
        (self.workers/self.worker.log).unlink()
        with self.assertRaises(ValueError):
            self.run_assessment()

    def test_duplicate_exec_or_final_and_mismatched_timing_cannot_pass(self):
        first, second = (self.report['evidence'][n] for n in ('first', 'second'))
        job = self.report['paidInferenceTiming']['jobs'][1]
        receipts = self.stages['claims'][1]['receipts']
        for key, targets in [('execClose', [job]), ('execClose', [second, receipts['award'], job]),
                             ('finalMarker', [second, receipts['award'], receipts['final'], job])]:
            old = second[key]
            for t in targets:
                t[key] = first[key]
            with self.subTest(key=key, changed=len(targets)), self.assertRaises(ValueError):
                paired_evidence(h(1), 'e'*40, self.completed, self.report, self.stages, self.cadence)
            for t in targets:
                t[key] = old


class FollowerOrigins(unittest.TestCase):
    """Use the native field names. No signing, network or ledger access."""

    def setUp(self):
        from paid_session_rewards import seal_stage_packets
        self.run = SessionVerdict()
        self.run.setUp()
        self.addCleanup(self.run.doCleanups)
        self.root = self.run.worker.root.resolve()
        self.workers = self.root / "ordinary-workers"
        self.run.worker.root = self.root
        self.run.workers = self.workers
        self.manifest = self.workers / "manifest.json"
        roster = json.loads(self.manifest.read_bytes())
        self.stages = self.run.stages
        self.run.report["timingProfile"] = dict(workerWindow="paired-clocks-v1")
        self.packets = {}
        for slot, claim in enumerate(self.stages["claims"]):
            directory = self.root / "panel-worker-preparation" / f"job-{slot + 1}"
            directory.mkdir(parents=True)
            for stage, receipt in claim["receipts"].items():
                i = len(roster["workers"])
                actor = receipt.get("actor")
                award = self.run.report["evidence"][("first", "second")[slot]]
                key = bytes([slot+1])*2592
                if actor:
                    actor = hashlib.sha3_512(b"MISAKA/private/TB1/PANEL/actor/v1" + key).hexdigest()
                    award["actor"] = receipt["actor"] = actor
                stem = "replay-" + actor if actor else stage
                op = dict(stage=stage)
                if actor:
                    op["replay_directory"] = str(directory / stem)
                request = directory / (stem + "-request.json")
                request.write_text(json.dumps(dict(slot=slot, operation=op)))
                output = directory / (stem + "-paid.json")
                roster["workers"].append(dict(command="follow-paid-claim", outputPacket=str(output),
                    request=dict(path=str(request), sha256=self.sha(request))))
                start = dict(index=i, pid=10+i, executable="cli", binarySha256="1"*64,
                             sourceCommit="e"*40, timingConfig=None)
                (self.workers / f"worker-{i}-started.json").write_text(json.dumps(start))
                receipt.update(sink=h(201), stateRoot=h(202))
                native = {k: v for k, v in receipt.items() if k not in ("workerActor", "packetPresent")}
                if stage != "award":
                    native.pop("slot")
                stdout = self.workers / f"worker-{i}.stdout"
                stdout.write_text("starting\n" + json.dumps(native) + "\n")
                # Final and award can observe a chain result without sending a packet.
                if actor or slot == 1:
                    ref = (bytes.fromhex(award["claim"] + award["attempt"] + award["execClose"])
                           + slot.to_bytes(8, "big") + bytes.fromhex(award["reservation"]))
                    payloads = dict(replay=[b"TB1RPL01" + key + bytes([1])*4627, b"MOE2REF1" + ref],
                                    final=[b"FOW1FN01", b"MOE2REF1" + ref, b"TB1QFW01abc"],
                                    award=[b"MOE3PAY1", b"MOE2REF2" + ref + b"context", b"TB1QFW01abc"])
                    data = dict(genesis=h(1), transactions=[dict(subnetworkId="4b" + "00"*19, payload=b.hex(),
                        inputs=[dict(signatureScript="01")]) for b in payloads[stage]])
                    if stage != "award":
                        data["g14_approval" if actor else "public_final"] = dict(
                            claim=claim["claim"], marker=receipt.get("finalMarker", h(300)), deadlineExclusive=600)
                    output.write_text(json.dumps(data))
                    self.packets[i] = output
                receipt.update(workerIndex=i, workerActor=actor, stage=stage, packetPresent=output.exists(),
                               stdoutSha256=self.sha(stdout))
        self.manifest.write_text(json.dumps(roster))
        self.roster = roster["workers"]
        seal_stage_packets(self.root, self.roster, self.stages)

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def inspect(self):
        from testnet12_session_verdict import stopped_followers
        return stopped_followers(self.root, self.workers, self.stages, self.sha(self.manifest), self.run.report["evidence"])

    def test_selected_inputs_rechecked_and_included(self):
        from unittest.mock import patch
        # Exercise assess routing separately from the economic ledger fixture.
        with patch("testnet12_session_verdict.stopped_settlements", return_value=("fixture", [])):
            inputs = self.run.run_assessment()["inputs"]
            expected = self.inspect()
            self.assertEqual(len(expected), 1 + 6*3 + 4)
            self.assertTrue(expected.items() <= inputs.items())
            (self.workers / "worker-6.stdout").unlink()
            with self.assertRaisesRegex(ValueError, "missing or indirect"):
                self.run.run_assessment()

    def test_changed_receipts_and_reused_worker(self):
        receipt = self.stages["claims"][1]["receipts"]["final"]
        for key, value in [("workerIndex", 2), ("workerIndex", True), ("stage", "award"),
                           ("slot", True), ("stateRoot", h(17)), ("stdoutSha256", "b"*64)]:
            with self.subTest(key=key):
                old = receipt[key]
                receipt[key] = value
                with self.assertRaises(ValueError):
                    self.inspect()
                receipt[key] = old

    def test_wrong_request_or_start_and_indirect_stdout(self):
        for path in [Path(self.roster[1]["request"]["path"]), self.workers / "worker-2-started.json"]:
            raw = path.read_bytes()
            path.write_text(json.dumps(dict(json.loads(raw), sourceCommit="a"*40)))
            with self.assertRaises(ValueError):
                self.inspect()
            path.write_bytes(raw)
        out = self.workers / "worker-2.stdout"
        out.rename(out.with_suffix(".other"))
        out.symlink_to(out.with_suffix(".other"))
        with self.assertRaisesRegex(ValueError, "indirect"):
            self.inspect()

    def test_replaced_or_missing_signed_file(self):
        out = self.packets[1]
        raw = out.read_bytes()
        out.write_bytes(raw + b" ")
        with self.assertRaisesRegex(ValueError, "original follower"):
            self.inspect()
        out.write_bytes(self.packets[4].read_bytes())
        with self.assertRaisesRegex(ValueError, "G14 signer"):
            self.inspect()
        out.unlink()
        with self.assertRaisesRegex(ValueError, "missing or indirect"):
            self.inspect()

    def test_wrong_job_or_unsigned_before_capture(self):
        out = self.packets[6]
        original = out.read_bytes()
        receipt = self.stages["claims"][1]["receipts"]["award"]
        for key, value in [("inputs", []), ("inputs", [dict(signatureScript="")]),
                           ("payload", (b"MOE2REF2" + bytes(233)).hex())]:
            data = json.loads(original)
            data["transactions"][1][key] = value
            out.write_text(json.dumps(data))
            receipt["packetSha256"] = self.sha(out)
            with self.assertRaises(ValueError):
                self.inspect()

    def test_native_award_slot_and_duplicate_fields(self):
        out = self.workers / "worker-3.stdout"
        raw = out.read_bytes().splitlines()[-1]
        receipt = self.stages["claims"][0]["receipts"]["award"]
        for encoded in [json.dumps(dict(json.loads(raw), slot=False)).encode(), b'{"slot":0,' + raw[1:]]:
            out.write_bytes(encoded)
            receipt["stdoutSha256"] = self.sha(out)
            with self.assertRaises(ValueError):
                self.inspect()


class SlowSession(SessionVerdict):
    interval = 617_038_304_000

    def test_slow_pair_still_requires_full_role_and_award_receipts(self):
        result = self.run_assessment()
        self.assertTrue(result["verified"])
        self.assertFalse(result["publicQualification"])
        self.assertFalse(result["pair"]["within600Seconds"])
        self.assertEqual(result["pair"]["intervalNs"], self.interval)
        self.stages["claims"][1]["rewardLockedAtOverlap"] = False
        with self.assertRaisesRegex(ValueError, "reward lock"):
            self.run_assessment()

    def test_wall_clock_replay_distinguishes_archived_duration_flag(self):
        manifest_path = self.workers/"manifest.json"
        manifest = json.loads(manifest_path.read_bytes())
        manifest["clock"]["mode"] = self.report["clockMode"] = "wall"
        manifest_path.write_text(json.dumps(manifest))
        timing = self.report["paidInferenceTiming"]
        timing.update(chainClockMode="wall", wallClockQualification=True)
        from testnet12_dag_miner import stopped_miners

        def replay():
            self.worker.write("ordinary-workers/award-report.json", self.report)
            return stopped_miners(self.workers)["replayedPair"]

        self.assertTrue(replay()["wallClockQualification"])
        timing["wallClockQualification"] = False
        with self.assertRaisesRegex(ValueError, "reported award timing"):
            replay()
        timing.pop("intervalPolicy")
        self.assertFalse(replay()["wallClockQualification"])
        timing["wallClockQualification"] = True
        with self.assertRaisesRegex(ValueError, "reported award timing"):
            replay()

    def test_old_failure_is_preserved_and_contradictions_rejected(self):
        self.completed.update(acceptancePassed=False, unassistedSuccessfulRuns=0,
                              status="TWO_AWARDS_CADENCE_FAILED")
        self.cadence["accepted"] = False
        with self.assertRaisesRegex(ValueError, "conflicting"):
            self.run_assessment()
        self.report["paidInferenceTiming"].pop("intervalPolicy")
        self.assertFalse(self.run_assessment()["verified"])
        self.cadence["accepted"] = True
        with self.assertRaisesRegex(ValueError, "conflicting"):
            self.run_assessment()
        self.completed.update(acceptancePassed=True, unassistedSuccessfulRuns=1,
                              status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED")
        with self.assertRaisesRegex(ValueError, "conflicting"):
            self.run_assessment()
