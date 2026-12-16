"""Unit checks only. No model's real-time run is certified here."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_inference_timing import measure_fleet_cadence
from paid_model_admission_fleet import BASE
from testnet12_dag_miner import attempts, fleet_overlap


def h(i):
    return f'{i:0128x}'


S = 10**9


class FleetTiming(unittest.TestCase):
    def setUp(self):
        self.events = []
        self.paid = [h(100+i) for i in range(6)]
        self.plan = dict(registered=self.paid + [BASE], genesis=h(1), network=h(2), bootId='boot',
                         windows=[dict(name='healthy', kind='parallel', affected=None, startNs=S, endNs=1300*S),
                                  dict(name='stopped', kind='stop', affected=self.paid[0], startNs=1300*S, endNs=2800*S)],
                         reviews=[])
        for i, model in enumerate(self.paid):
            node = 'miner-' + str(i//2)
            r = dict(genesis=h(1), network=h(2), bootId='boot', nodeId=node, clock='CLOCK_MONOTONIC',
                     miner=h(20+i), model=model, inventory=h(30+i), owner=h(40+i), jobs=[])
            self.plan['reviews'].append(r)
            for j, start in enumerate((50, 650, 1250, 1450, 2050, 2650)):
                if i == 0 and j >= 3:
                    break
                k = 1000 + i * 10 + j
                r['jobs'].append(dict(registration=h(k+100), reservation=h(k), descriptor=h(k+200),
                                      execClose=h(50+j), slot=i))
                self.events.append(dict(kind='inference_started', node_id=node, network_id=h(2), genesis=h(1),
                    boot_id='boot', timestamp_basis='occurrence', worker_path='paid_hex64', role='miner',
                    identity_complete=True, job_id_basis='signed_exec_slot_reservation', model_id=model,
                    inventory_root=h(30+i), producer_id=h(20+i), owner_id=h(40+i), job_id=h(k),
                    registration_id=h(k+100), descriptor=h(k+200), exec_slot=str(i), execution_anchor=h(50+j),
                    host_monotonic_ns=str(start*S+i)))

    def run_plan(self):
        return measure_fleet_cadence(self.events, self.plan)

    def test_parallel_slots_shared_workers_and_base(self):
        v = self.run_plan()
        self.assertFalse(v['publicQualification'])
        self.assertEqual(v['unscheduledFaultKinds'], ['error', 'expiry'])
        for phase, count in [('healthy', 6), ('stopped', 5)]:
            m = v['windows'][phase]
            self.assertEqual(m['status'], 'OBSERVED_WITHIN_TARGET')
            self.assertEqual(len(m['measurements']), count)
            self.assertNotIn(BASE, m['measurements'])
            self.assertEqual(m['measurements'][self.paid[2]]['maxNs'], 600*S)

    def test_one_nanosecond_late_does_not_pass(self):
        self.events[-1]['host_monotonic_ns'] = str(2650*S+6)
        r = self.run_plan()['windows']
        self.assertEqual(r['stopped']['status'], 'EXCEEDED')
        self.assertEqual(r['healthy']['status'], 'OBSERVED_WITHIN_TARGET')

    def test_retry_does_not_fix_a_stall(self):
        self.events.append(dict(self.events[0], host_monotonic_ns=str(200*S)))
        self.events[1]['host_monotonic_ns'] = str(660*S)
        self.assertEqual(self.run_plan()['windows']['healthy']['status'], 'EXCEEDED')

    def test_lost_worker_is_insufficient_and_others_are_measured(self):
        self.events.pop()
        r = self.run_plan()['windows']['stopped']['measurements']
        self.assertEqual(r[self.paid[-1]]['status'], 'INSUFFICIENT')
        self.assertEqual(r[self.paid[1]]['status'], 'OBSERVED_WITHIN_TARGET')

    def test_no_duplicate_paid_classes_or_base_substitution(self):
        for model in [BASE, self.paid[0]]:
            self.plan['reviews'][1]['model'] = model
            with self.assertRaises(ValueError):
                self.run_plan()

    def test_cannot_share_a_signed_slot(self):
        self.plan['reviews'][1]['jobs'][0]['slot'] = 0
        with self.assertRaises(ValueError):
            self.run_plan()

    def test_wrong_model_and_unreviewed_start_do_not_disappear(self):
        self.events.append(dict(self.events[-1], model_id=self.paid[1]))
        with self.assertRaises(ValueError):
            self.run_plan()
        self.events[-1]['job_id'] = h(12000)
        with self.assertRaises(ValueError):
            self.run_plan()

    def test_phases_cannot_overlap_or_use_another_boot(self):
        self.plan['windows'][1]['startNs'] -= 1
        with self.assertRaises(ValueError):
            self.run_plan()
        self.plan['windows'][1]['startNs'] += 1
        self.plan['reviews'][1]['bootId'] = 'other'
        with self.assertRaises(ValueError):
            self.run_plan()

    def test_fault_label_is_not_proof_and_boundary_is_half_open(self):
        self.plan['windows'][0]['endNs'] = self.plan['windows'][1]['startNs'] = 1250*S
        v = self.run_plan()
        self.assertEqual(v['faultEvidence'], 'NOT_CHECKED')
        self.assertEqual(v['windows']['stopped']['affectedStarts'], 1)
        self.assertEqual(v['windows']['healthy']['status'], 'INSUFFICIENT')

    def test_unreviewed_inference_outside_capture_and_missing_clock(self):
        self.events.append(dict(self.events[0], job_id=h(12345), host_monotonic_ns='2'))
        self.assertEqual(self.run_plan()['windows']['healthy']['status'], 'OBSERVED_WITHIN_TARGET')
        self.plan['bootId'] = 'unavailable'
        with self.assertRaises(ValueError):
            self.run_plan()

    def intervals(self):
        records = []
        for i, r in enumerate(self.plan['reviews']):
            job = r['jobs'][0]
            records.append(dict(node=r['nodeId'], model=r['model'], network=h(2), bootId='boot',
                                workerPath='paid_hex64', producer=r['miner'], inventory=r['inventory'],
                                owner=r['owner'], executionAnchor=job['execClose'], **job,
                                startNs=S+i, finishNs=2*S, stage='miss'))
        return records

    def test_successful_overlap_clips_at_boundary_and_counts_models_once(self):
        records = self.intervals()
        records += [dict(records[0]), dict(records[2], startNs=0, finishNs=S)]
        self.assertEqual(fleet_overlap(records, self.plan)['healthy']['simultaneousNs'], S-5)
        for row in records:
            row.update(startNs=1299*S, finishNs=1302*S)
        result = fleet_overlap(records, self.plan)
        self.assertEqual(result['healthy']['simultaneousNs'], S)
        self.assertEqual(result['stopped']['simultaneousNs'], 2*S)
        self.assertEqual(result['stopped']['observedPeakModels'], 5)

    def test_serial_missing_and_failed_work_do_not_establish_simultaneous_inference(self):
        records = self.intervals()
        records[-1].update(startNs=2*S, finishNs=3*S)
        for stage in ('miss', 'started', 'failed'):
            records[-1]['stage'] = stage
            if stage != 'miss':
                records[-1]['startNs'] = S
            value = fleet_overlap(records + records[:2], self.plan)['healthy']
            self.assertFalse(value['fullOverlapObserved'])
            self.assertEqual(value['observedPeakModels'], 5)
        self.assertFalse(fleet_overlap([], self.plan)['healthy']['fullOverlapObserved'])

    def test_finish_and_ticket_must_keep_identity_even_when_timing_matches(self):
        row = dict(self.events[0], process_id=5, config_sha256='c'*64, attempt_label='a'*64,
                   observer_session_id='obs', attempt_id='obs:1', details=dict(outcome='started'))
        finish = dict(row, kind='inference_finished', details=dict(outcome='ok'), host_monotonic_ns=str(60*S))
        ticket = dict(finish, kind='paid_ticket_evaluated', details=dict(qualified=False))
        for item in (finish, ticket):
            for k in ('owner_id', 'producer_id', 'inventory_root', 'model_id', 'boot_id', 'worker_path'):
                item[k] = 'different'
                with self.assertRaises(ValueError):
                    attempts([row, finish, ticket], h(1), {'miner-0': 'c'*64})
                item[k] = row[k]
        records = attempts([row, finish, ticket], h(1), {'miner-0': 'c'*64})
        self.assertEqual(fleet_overlap(records, self.plan)['healthy']['observedPeakModels'], 1)
        records[0]['bootId'] = 'other'
        with self.assertRaises(ValueError):
            fleet_overlap(records, self.plan)
