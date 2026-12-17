"""Stopped paid-worker evidence fixtures. No ledger or external process."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_dag_miner import inference_overlap, join_slots, stopped_miners


def h(n):
    return f'{n:0128x}'


class MinerEvidence(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        (self.root/'timing').mkdir()
        cfg = 'timing/miner-0.json'
        binary = '1'*64
        self.write(cfg, dict(node_id='miner-0', run_id='local-paid'))
        self.write('manifest.json', dict(genesis=h(1), sourceCommit='e'*40, clock=dict(mode='accelerated'),
                   workerBinary=dict(path='cli', sha256=binary), workers=[dict(command='mine-paid-series')]))
        self.write('worker-0-started.json', dict(index=0, pid=10, binarySha256=binary, sourceCommit='e'*40,
                   executable='cli', timingConfig='/work/'+cfg))
        name = 'events.local-paid.miner-0.10-ab.jsonl'
        self.log = 'timing/'+name
        common = dict(observation_seq='1', run_id='local-paid', node_id='miner-0', process_id=10,
                      process_start_identity=dict(pid=10), observer_session_id='10-ab', output_basename=name,
                      source_build_sha256=binary, schema='palw-runtime-events-v1', dropped_before='0',
                      genesis=h(1), timestamp_basis='occurrence', identity_complete=True, boot_id='boot',
                      role='miner', worker_path='paid_hex64', network_id=h(3), job_id=h(4),
                      job_id_basis='signed_exec_slot_reservation', attempt_id='10-ab:1', execution_anchor=h(5),
                      registration_id=h(6), descriptor=h(7), exec_slot='0', attempt_label='a'*64,
                      config_sha256=hashlib.sha256((self.root/cfg).read_bytes()).hexdigest())
        self.events = [dict(common, kind='inference_started', details=dict(outcome='started'), host_monotonic_ns='1'),
                       dict(common, kind='inference_finished', observation_seq='2', details=dict(outcome='ok'),
                            host_monotonic_ns='13'),
                       dict(common, kind='paid_ticket_evaluated', observation_seq='3', details=dict(qualified=False),
                            host_monotonic_ns='14')]
        self.status = dict(observer_session_id='10-ab', output_basename=name, source_build_sha256=binary, node_id='miner-0', run_id='local-paid',
                           schema='palw-runtime-events-status-v1', state='active', dropped_events='0')
        self.packet = dict(targetHex='00'+'8'*64, close=h(5), registrationKey=h(6), attempt='a'*64,
                           descriptor=h(7), slot=0, result=dict(outcome='ticket_misses_target', ticket='9'*64,
                           target='00'+'8'*64, transactions=[]))

    def write(self, name, value):
        (self.root/name).write_text(json.dumps(value))

    def collect(self):
        raw = ''.join(json.dumps(r)+'\n' for r in self.events)
        (self.root/self.log).write_text(raw)
        self.write(self.log+'.status.json', dict(self.status, written_bytes=str(len(raw)),
                   last_written_sequence=str(len(self.events))))
        self.write('worker-0.stdout', self.packet)
        return stopped_miners(self.root)

    def test_unqualified_start_is_observed_but_no_interval_is_inferred(self):
        result = self.collect()
        self.assertEqual((result['observedStarts'], result['cliCheckedMisses'], result['observedQualified']), (1, 1, 0))
        self.assertFalse(result['qualification'])
        self.assertEqual(result['clocks'][0]['intervalsNs'], [])
        self.assertEqual(result['attempts'][0]['inferenceNs'], 12)
        cycle = dict(executionAnchor=h(5), slots=[dict(job=h(99), reservation=h(4), claim=None)])
        bound = join_slots(result['attempts'], cycle)
        self.assertEqual(bound[0]['job'], h(99))
        self.assertFalse(bound[0]['sameClaim'])
        cycle['slots'][0]['reservation'] = h(99)
        with self.assertRaises(ValueError):
            join_slots(result['attempts'], cycle)

    def test_changed_identity_time_order_and_false_miss_fail(self):
        for mapping, key, wrong in [(self.status, 'dropped_events', '1'), (self.events[0], 'process_id', 11),
                                    (self.events[1], 'host_monotonic_ns', '0'), (self.events[1], 'job_id', h(999)),
                                    (self.events[2], 'config_sha256', 'a'*64), (self.events[2], 'observation_seq', '2'),
                                    (self.packet['result'], 'ticket', '1'*64), (self.packet, 'close', h(9))]:
            old, mapping[key] = mapping[key], wrong
            with self.assertRaises(ValueError):
                self.collect()
            mapping[key] = old

    def test_overlap_counts_reservations_once_and_separates_boot_anchor_and_incomplete(self):
        def run(slot, start, finish, boot='A', anchor=1, stage='qualified'):
            return dict(bootId=boot, executionAnchor=h(anchor), reservation=h(slot), stage=stage,
                        startNs=start, finishNs=finish)
        observed = inference_overlap([run(1, 0, 11), run(1, 1, 8), run(2, 5, 8), run(3, 8, 10),
                                      run(4, 0, 42, stage='started'), run(5, 1, 4, stage='failed'),
                                      run(6, 0, 10, boot='B'), run(7, 0, 10, anchor=2)])
        self.assertEqual(len(observed), 3)
        self.assertEqual([row['peakConcurrentReservations'] for row in observed], [2, 1, 1])
        self.assertEqual([row['parallelNs'] for row in observed], [5, 0, 0])
        self.assertEqual(observed[0]['completedReservations'], 3)
        self.assertEqual(observed[0]['excludedAttempts'], 2)

    def test_partial_and_winning_attempts_are_not_awards(self):
        self.packet = {}
        last = self.events.pop()
        self.assertEqual(self.collect()['attempts'][0]['stage'], 'finished')
        self.events.append(dict(last, details=dict(qualified=True), claim_id=h(25)))
        result = self.collect()
        self.assertEqual(result['observedQualified'], 1)
        outcome = dict(slot=0, claim=h(25), registration=h(6), attemptLabel='a'*64, finalId=h(28))
        cycle = dict(executionAnchor=h(5), slots=[dict(job=h(99), reservation=h(4), claim=h(25))],
                     outcomes=dict(slots=[outcome]))
        link, = join_slots(result['attempts'], cycle)
        self.assertTrue(link['checkedRegistration'] and link['checkedAttempt'])
        self.assertIsNone(link['certificate'])
        for k, bad in [('attemptLabel', 'b'*64), ('registration', h(100))]:
            old, outcome[k] = outcome[k], bad
            with self.assertRaises(ValueError):
                join_slots(result['attempts'], cycle)
            outcome[k] = old
        self.assertFalse(result['qualification'])

    def test_replay_six_separate_observations_without_inventing_a_common_tip(self):
        from paid_inference_timing import match_paid_starts
        from paid_fleet_slots import BASE, check_fleet_slots, network_domain
        peers = [dict(node=f'peer-{k}', rpc=f'127.0.0.1:{5000+k}') for k in range(4)]
        packet = dict(outcome='four_node_model_award_pairs', qualification=False, reviews={})
        domain = network_domain('devnet-1', h(1)).hex()
        plan = dict(genesis=h(1), network=domain, registered=[BASE], bootId='boot', reviews=[],
                    sourceCommit='e'*40, workerSha256='1'*64, clockMode='accelerated')
        phases, self.events, self.packet = self.events, [], {}
        for i in range(6):
            model = h(100+i)
            plan['registered'].append(model)
            review = dict(model=model, bootId='boot', nodeId='miner-0', network=domain, clock='CLOCK_MONOTONIC',
                          genesis=h(1), inventory=h(120+i), owner=h(140+i), miner=h(160+i), jobs=[])
            plan['reviews'].append(review)
            evidence = dict(genesis=h(1), tip=h(200+i), tipParent=h(199+i), tipRoot=h(220+i))
            for j, which in enumerate(('first', 'second')):
                n = 2*i+j
                job = dict(execClose=h(300+n), slot=0, reservation=h(400+n), registration=h(500+n), descriptor=h(600+n))
                review['jobs'].append(job)
                evidence[which] = dict(job, model=model, claim=h(700+n), award=h(800+n), finalMarker=h(900+n),
                    attempt='a'*64, original=h(1000+n), work=h(1100+n), registrationTx=h(1200+n),
                    execCertificate=h(1300+n), registrationBlue=100+n, registrationKey=job['registration'],
                    identityScope='selected_awarded_slot_only', owner=review['owner'], producer=review['miner'],
                    inventory=review['inventory'])
                for k, phase in enumerate(phases):
                    row = dict(phase, observation_seq=str(len(self.events)+1), attempt_id=f'10-ab:{n+1}',
                               model_id=model, inventory_root=review['inventory'], owner_id=review['owner'],
                               producer_id=review['miner'], network_id=domain, descriptor=job['descriptor'],
                               registration_id=job['registration'], job_id=job['reservation'],
                               execution_anchor=job['execClose'], canonical_attempt=None,
                               host_monotonic_ns=str(n*100+int(phase['host_monotonic_ns'])))
                    if k == 2:
                        row.update(details=dict(qualified=True), claim_id=h(700+n))
                    self.events.append(row)
            timing = match_paid_starts(self.events, evidence, 'accelerated')
            raw = ''.join(json.dumps(r)+chr(10) for r in self.events).encode()
            timing['telemetryFiles'] = [dict(path=self.log, observedBytes=len(raw), lastSequence=len(self.events),
                                             prefixSha256=hashlib.sha256(raw).hexdigest())]
            pair = dict(outcome='four_node_award_overlap', clockMode='accelerated', timingSourceCommit='e'*40,
                        evidence=evidence, paidInferenceTiming=timing, workerStartBlock=h(99),
                        peers=peers, finalObservedSink=h(210+i))
            packet['reviews'][model] = pair
            self.write('award-report.json.'+model+'.json', pair)
        self.write('award-report.json', packet)
        result = self.collect()
        self.assertEqual(len(result['replayedPairs']), 6)
        self.assertNotIn('replayedPair', result)
        summary = check_fleet_slots(plan, result, [packet])
        self.assertEqual(len(summary['byModel']), 6)
        self.assertFalse(summary['commonCheckpointVerified'] or summary['qualification'])
        with self.assertRaises(ValueError):
            check_fleet_slots(plan, result, list(packet['reviews'].values()))
        for target, key, wrong in [(pair, 'workerStartBlock', h(999)), (pair, 'finalObservedSink', h(999)),
                (pair['evidence'], 'tip', h(200)), (pair['evidence']['first'], 'model', BASE),
                (packet, 'outcome', 'unrecognized_fleet')]:
            saved, target[key] = target[key], wrong
            self.write('award-report.json', packet)
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.collect()
            target[key] = saved
        for failure in ('paid_fleet_worker_failure', 'incomplete_model_award_pairs'):
            self.write('award-report.json', dict(packet, outcome=failure, qualification=False))
            failed = self.collect()
            self.assertEqual(failed['observedStarts'], 12)
            self.assertEqual(failed['failedFleet']['reviewedAwardsAccepted'], 0)
            self.assertNotIn('replayedPairs', failed)
            self.assertNotIn('replayedPair', failed)
        self.write('award-report.json', packet)
        self.events[0]['model_id'] = h(999)
        with self.assertRaises(ValueError):
            self.collect()

    def test_gc2_single_miner_binds_all_phases_to_selected_awards(self):
        from paid_inference_timing import match_paid_starts
        from testnet12_dag_parallel import container_attempt_label
        self.packet = {}
        phases, self.events = self.events, []
        evidence = dict(genesis=h(1))
        for i, name in enumerate(('first', 'second')):
            label = container_attempt_label(h(100+i)).hex()
            evidence[name] = dict(execClose=h(5+i), slot=i, reservation=h(40+i), claim=h(50+i),
                                  canonicalAttempt=h(100+i), containerAttempt=label, work=h(110+i),
                                  award=h(60+i), finalMarker=h(70+i), identityScope='selected_awarded_slot_only',
                                  registrationKey=h(80+i), model=h(11), inventory=h(12), descriptor=h(13),
                                  producer=h(14), owner=h(15))
            for j, phase in enumerate(phases):
                row = dict(phase, observation_seq=str(len(self.events)+1), attempt_id=f'10-ab:{i+1}',
                           job_id=h(40+i), execution_anchor=h(5+i), exec_slot=str(i), canonical_attempt=h(100+i),
                           work_key=h(110+i), attempt_label=label, registration_id=h(80+i), model_id=h(11),
                           inventory_root=h(12), descriptor=h(13), producer_id=h(14), owner_id=h(15),
                           host_monotonic_ns=str(i*100+int(phase['host_monotonic_ns'])))
                if j == 2:
                    row.update(details=dict(qualified=True), claim_id=h(50+i))
                self.events.append(row)
        timing = match_paid_starts(self.events, evidence, 'accelerated')
        def replay():
            # Recompute the prefix to exercise identity checks, not file corruption.
            raw = ''.join(json.dumps(row)+chr(10) for row in self.events).encode()
            timing['telemetryFiles'] = [dict(path=self.log, observedBytes=len(raw), lastSequence=6,
                                             prefixSha256=hashlib.sha256(raw).hexdigest())]
            self.write('award-report.json', dict(outcome='four_node_award_overlap', clockMode='accelerated',
                       timingProfile=dict(settlementPolicy='two-job-v1'), timingSourceCommit='e'*40,
                       evidence=evidence, paidInferenceTiming=timing))
            return self.collect()
        self.assertEqual(replay()['replayedPair']['intervalNs'], 100)
        for field in ('registration_id', 'model_id', 'inventory_root', 'descriptor', 'producer_id', 'owner_id', 'work_key'):
            old = self.events[3][field]
            for row in self.events[3:]:
                row[field] = h(999)
            with self.subTest(field=field), self.assertRaises(ValueError):
                replay()
            for row in self.events[3:]:
                row[field] = old
        del evidence['first']['identityScope']
        with self.assertRaises(ValueError):
            replay()

    def test_archived_pair_replays_only_distinct_execs_and_exact_prefix(self):
        from paid_inference_timing import match_paid_starts
        self.packet = {}
        evidence = dict(genesis=h(1))
        phases, self.events = self.events, []
        for i, name in enumerate(('first', 'second')):
            evidence[name] = dict(execClose=h(5+i), slot=i, reservation=h(40+i), claim=h(50+i),
                                  attempt='a'*64, award=h(60+i), finalMarker=h(70+i))
            for j, phase in enumerate(phases):
                row = dict(phase, observation_seq=str(len(self.events)+1), attempt_id=f'10-ab:{i+1}',
                           job_id=h(40+i), execution_anchor=h(5+i), exec_slot=str(i), canonical_attempt=None,
                           host_monotonic_ns=str(i*600_000_000_000+int(phase['host_monotonic_ns'])))
                if j == 2:
                    row.update(details=dict(qualified=True), claim_id=h(50+i))
                self.events.append(row)
        self.collect()
        raw = (self.root/self.log).read_bytes()
        timing = match_paid_starts(self.events, evidence, 'accelerated')
        timing.pop('nodeId')
        for job in timing['jobs']:
            job.pop('execClose')
        snapshot = dict(path='/old/'+self.log, observedBytes=len(raw), lastSequence=6,
                        prefixSha256=hashlib.sha256(raw).hexdigest())
        timing['telemetryFiles'] = [snapshot]
        report = dict(outcome='four_node_award_overlap', clockMode='accelerated',
                      timingSourceCommit='e'*40, evidence=evidence, paidInferenceTiming=timing)
        self.write('award-report.json', report)
        self.events.append(dict(self.events[-1], kind='other', observation_seq='7'))
        result = self.collect()
        self.assertEqual(result['replayedPair']['intervalNs'], 600_000_000_000)
        self.assertEqual(result['replayedPair']['nodeId'], 'miner-0')
        self.assertFalse(result['qualification'])
        for item, key, wrong in [(snapshot, 'prefixSha256', 'b'*64), (snapshot, 'lastSequence', 5),
                                 (snapshot, 'path', '/other/x'), (timing, 'intervalNs', 1),
                                 (evidence['second'], 'execClose', h(5))]:
            saved, item[key] = item[key], wrong
            self.write('award-report.json', report)
            with self.assertRaises(ValueError):
                self.collect()
            item[key] = saved
