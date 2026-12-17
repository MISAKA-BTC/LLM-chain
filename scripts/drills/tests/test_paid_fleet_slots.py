import sys
import unittest
from copy import deepcopy
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_fleet_slots import BASE, check_fleet_slots, container_attempt_label, network_domain


def h(i):
    return f'{i:0128x}'


class FleetSlots(unittest.TestCase):
    def setUp(self):
        ids = [h(i + 10) for i in range(6)]
        run = dict(genesis=h(1), workerSha256='a'*64, sourceCommit='b'*40, clockMode='wall')
        network = network_domain('devnet-1', h(1)).hex()
        self.plan = dict(run, network=network, registered=[BASE, *ids], bootId='host', reviews=[],
                         consensusParamsId='c'*64)
        self.miner = dict(run, diagnosticOnly=True, qualification=False, observedStarts=6, attempts=[])
        self.pairs = []
        for i, model in enumerate(ids):
            job = dict(execClose=h(20+i), slot=0, reservation=h(30+i), registration=h(40+i), descriptor=h(50+i))
            review = dict(genesis=h(1), network=network, bootId='host', clock='CLOCK_MONOTONIC', nodeId='miner-0',
                          model=model, owner=h(60+i), miner=h(70+i), inventory=h(80+i), jobs=[job])
            self.plan['reviews'].append(review)
            attempt = container_attempt_label(h(90+i)).hex()
            self.miner['attempts'].append(dict(node='miner-0', bootId='host', network=network, workerPath='paid_hex64',
                model=model, owner=review['owner'], producer=review['miner'], inventory=review['inventory'],
                executionAnchor=job['execClose'], registration=job['registration'], descriptor=job['descriptor'],
                slot=0, reservation=job['reservation'], attemptId=f'process:{i}', attemptLabel=attempt,
                stage='qualified', claim=h(100+i)))
            award = dict(model=model, claim=h(100+i), reservation=job['reservation'], slot=0,
                         execClose=job['execClose'], registrationBlue=100+i, registrationTx=h(110+i),
                         execCertificate=h(120+i), canonicalAttempt=h(90+i), containerAttempt=attempt,
                         award=h(130+i), work=h(140+i), original=h(150+i), finalMarker=h(160+i))
            if i % 2 == 0:
                self.pairs.append(dict(outcome='four_node_award_overlap', finalObservedSink=h(2),
                    peers=[dict(node=f'peer-{k}', rpc=f'127.0.0.1:{5000+k}') for k in range(4)],
                    evidence=dict(genesis=h(1), tip=h(2), tipParent=h(3), tipRoot=h(4), first=award)))
            else:
                self.pairs[-1]['evidence']['second'] = award

    def check(self, captures):
        return check_fleet_slots(self.plan, self.miner, captures)

    def test_selected_pairs_are_partial_even_with_six_awards(self):
        report = self.check(self.pairs)
        self.assertEqual(report['ordinaryTb1Awards'], 6)
        self.assertFalse(report['complete'] or report['qualification'] or report['publicQualification'])
        self.assertFalse(report['reviewed'][h(30)]['registrationKeyChecked'])
        self.assertEqual(self.check([])['scope'], 'UNOBSERVED')
        self.miner['attempts'][-1].update(stage='miss', claim=None)
        self.assertEqual(self.check(self.pairs[:2])['uncoveredReservations'], [h(34), h(35)])
        with self.assertRaises(ValueError):
            self.check(self.pairs)

    def test_extended_award_checks_each_selected_id_and_preserves_legacy_limits(self):
        pair = self.pairs[0]
        for i, which in enumerate(('first', 'second')):
            a = self.miner['attempts'][i]
            pair['evidence'][which].update(identityScope='selected_awarded_slot_only', owner=a['owner'],
                producer=a['producer'], registrationKey=a['registration'], inventory=a['inventory'],
                descriptor=a['descriptor'])
        report = self.check([pair])
        self.assertTrue(report['reviewed'][h(30)]['registrationKeyChecked'])
        self.assertFalse(report['complete'])
        self.assertEqual(len(report['uncoveredReservations']), 4)
        for key in ('owner', 'producer', 'registrationKey', 'descriptor', 'inventory', 'identityScope'):
            changed = deepcopy(pair)
            del changed['evidence']['second'][key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.check([changed])
            changed['evidence']['second'][key] = h(301)
            with self.assertRaises(ValueError):
                self.check([changed])

    def test_retries_never_supply_another_slot_or_count_twice(self):
        retry = dict(self.miner['attempts'][0], attemptId='retry:1', stage='failed', claim=None)
        self.miner['attempts'].append(retry)
        self.miner['observedStarts'] += 1
        self.assertEqual(self.check(self.pairs)['ordinaryTb1Awards'], 6)
        for key in ('model', 'inventory', 'registration', 'owner', 'producer', 'executionAnchor', 'descriptor',
                    'workerPath', 'node', 'network', 'bootId', 'reservation'):
            old, retry[key] = retry[key], h(999)
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.check(self.pairs)
            retry[key] = old
        self.miner['attempts'].pop(1)
        self.miner['observedStarts'] -= 1
        with self.assertRaises(ValueError):
            self.check(self.pairs)

    def test_foreign_misaligned_duplicate_and_same_slot(self):
        with self.assertRaises(ValueError):
            self.check(self.pairs * 2)
        for field, bad in [('model', BASE), ('slot', False), ('reservation', h(31)), ('canonicalAttempt', h(91)),
                           ('claim', h(101)), ('execClose', h(21))]:
            reports = deepcopy(self.pairs)
            reports[0]['evidence']['first'][field] = bad
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.check(reports)
        self.pairs[1]['evidence']['tipRoot'] = h(999)
        with self.assertRaises(ValueError):
            self.check(self.pairs)
        self.pairs[0]['peers'][3] = self.pairs[0]['peers'][0]
        with self.assertRaises(ValueError):
            self.check(self.pairs[:1])
        self.plan['reviews'][1]['jobs'][0]['execClose'] = h(20)
        with self.assertRaisesRegex(ValueError, 'duplicate reservation or EXEC slot'):
            self.check([])

    def test_minimal_outcomes_cannot_establish_tb1_selection(self):
        slot = dict(slot=0, offer=h(301), job=h(302), modelClass=h(10), reservation=h(30), claim=h(100))
        outcome = dict(slot=0, claim=h(100), admissionPending=False, registration=h(40))
        cycle = dict(frozen=True, sequence=1, fastProfile=h(303), executionAnchor=h(20), offers=1,
                     slots=[slot], outcomes=dict(slots=[outcome]))
        capture = dict(diagnosticOnly=True, qualification=False, peers=['a','b','c','d'], genesis=h(1),
                       params='c'*64, tip=h(2), stateRoot=h(304), profile=h(305), fastProfile=h(303),
                       effectiveOrderRoot=h(306), certifiedIndexRoot=h(307), offers=1, sequence=1, cycles=[cycle])
        result = self.check([capture])
        self.assertEqual(result['ordinaryTb1Awards'], 0)
        self.assertFalse(result['complete'])
        self.assertFalse(result['reviewed'][h(30)]['attemptLabelChecked'])
        with self.assertRaises(ValueError):
            self.check([capture, self.pairs[1]])
        outcome['admissionPending'] = True
        with self.assertRaises(ValueError):
            self.check([capture])
        outcome.update(admissionPending=False, registration=h(41))
        with self.assertRaises(ValueError):
            self.check([capture])


if __name__ == '__main__':
    unittest.main()
