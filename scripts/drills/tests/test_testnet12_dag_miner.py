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
