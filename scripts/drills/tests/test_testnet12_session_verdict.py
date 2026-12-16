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

    def run_assessment(self):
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
                                      closure=lambda: (dict(genesis=h(1)), root),
                                      snapshots=lambda _: ({i: (summary, None) for i in range(6)}, [])))

    def test_new_profile_cannot_drop_all_settlement_files(self):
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
