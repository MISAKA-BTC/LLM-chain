"""Synthetic Holder logs and selected views only."""
from copy import deepcopy
from hashlib import sha3_512
from unittest import TestCase

import testnet12_tb1_trial_vss as vss

ASSIGNMENT = '11'*64
TIP = '22'*64
ACTIVATION = '33'*64
PREFIX = 'local [INFO] [palw-tb1-holder] '


def lines(seat):
    yield (f'{PREFIX}selected common duty prepared generation=1 assignment={ASSIGNMENT} activation={ACTIVATION} '
           f'seat={seat} tip={TIP} import=7')
    for purpose, cut, release in [('EXEC', 100, 200), ('PANEL', 110, 210), ('ROLE', 120, 220)]:
        yield (f'{PREFIX}VSS exchange complete assignment={ASSIGNMENT} seat={seat} purpose={purpose} '
               f'exchange_tip={"44"*64} exchange_blue=80 exchange_daa=40 elapsed_ms={1000+seat} start_tip={TIP} '
               f'start_import_epoch=7 exchange_import_epoch=7 completion_tip={"55"*64} completion_blue=81 '
               f'completion_daa=41 exchange_cut_blue={cut} release_from_daa={release} '
               'sample_usable=true transfers_contiguous=true')


def window(seat, purpose='PANEL', *, blue=145, daa=78, completed=30, elapsed=1700):
    cut = {'EXEC': 100, 'PANEL': 110, 'ROLE': 120}[purpose]
    return (f'{PREFIX}VSS window observed assignment={ASSIGNMENT} seat={seat} purpose={purpose} '
            f'tip={"66"*64} blue={blue} daa={daa} import=7 elapsed_ms={elapsed} '
            f'exchange_cut_blue={cut} release_from_daa={cut+100} completed={completed} attempted=0 '
            'timeouts=0 missing_rows=57 interrupted=false')


def panel(counts):
    return ready_view(counts, 'PANEL')


def ready_view(counts, purpose):
    i = ('EXEC', 'PANEL', 'ROLE').index(purpose)
    ready_blue = 140 + i*10
    end = dict(anchor='66'*64, transcriptRoot='77'*64)
    ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes.fromhex(ASSIGNMENT)+i.to_bytes(8, 'little'))
    dealers = [dict(dealer=i, readyHolders=list(range(n)), vssEnd=end) for i, n in enumerate(counts)]
    qualified = [i for i, n in enumerate(counts) if n >= 3]
    tip = ('87', '88', '89')[i]*64
    view = dict(purpose=purpose, roundRef=ref.hexdigest(), selectedTip=tip, readyCut='99'*64, dealers=dealers,
                qualifiedDealers=qualified, dealerQuorumMet=len(qualified) >= 3)
    return dict(selected=tip, blue=ready_blue,
                cuts={str(ready_blue-10): end['anchor'], str(ready_blue): view['readyCut']},
                views={str(i): deepcopy(view) for i in range(8)})


class TrialVss(TestCase):
    def setUp(self):
        self.logs = {str(i): list(lines(i)) for i in range(4)}
        self.generation = dict(generation=1, assignment=ASSIGNMENT, keysRegistered=4, startBlock='aa'*64)
        self.proposal = dict(rounds={
            purpose: dict(vssAndFreezeBlue=[x+10*i for x in (100,110,120,130,140,170)], releaseFromDaa=200+10*i)
            for i, purpose in enumerate(('EXEC', 'PANEL', 'ROLE'))
        })

    def report(self, snapshot=None):
        return vss.report(self.logs, self.generation, self.proposal, panel=snapshot)

    def test_timely_exchanges_cannot_establish_panel_quorum(self):
        result = self.report(panel([4, 3, 2, 1]))
        self.assertTrue(result['observationsComplete'] and result['allSamplesWithinWindow'])
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 4)
        self.assertEqual(result['usableElapsedMs']['PANEL']['maximum'], 1003)
        self.assertEqual(result['samples'][4]['exchange_cut_blue'], 110)
        self.assertEqual(result['panel']['state'], 'InsufficientQualifiedDealers')
        self.assertEqual(result['panel']['qualifiedDealers'], [0, 1])
        self.assertFalse(result['jointPreparationConfirmed'] or result['publicTimingConfirmed'])

    def test_strict_cut_and_unusable_sample_are_separate(self):
        line = self.logs['0'][2].replace('sample_usable=true', 'sample_usable=false')
        self.logs['0'][2] = line.replace('completion_blue=81', 'completion_blue=110')
        self.logs['1'][2] = self.logs['1'][2].replace('usable=true', 'usable=false').replace('completion_daa=41', 'completion_daa=210')
        self.logs['2'][2] = self.logs['2'][2].replace('usable=true', 'usable=false').replace('contiguous=true', 'contiguous=false')
        result = self.report(panel([4, 3, 3, 2]))
        self.assertTrue(result['observationsComplete'])
        self.assertFalse(result['allSamplesWithinWindow'])
        self.assertEqual(result['samples'][4]['timing'], 'CutReachedAtCompletion')
        self.assertEqual(result['samples'][4]['elapsed_ms'], 1000)
        self.assertEqual(result['samples'][5]['limitsReached'], ['completion_daa'])
        self.assertEqual(result['samples'][6]['timing'], 'Unknown')
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 1)
        self.assertEqual(result['panel']['state'], 'QuorumMet')

    def test_lost_or_repeated_lines_never_supply_a_duration(self):
        self.logs['0'].pop(0)
        self.logs['1'].pop(2)
        self.logs['2'].append(self.logs['2'][2])
        self.logs['3'][2] = (f'{PREFIX}VSS completion header unavailable assignment={ASSIGNMENT} '
                             f'seat=3 purpose=PANEL completion_tip={TIP}')
        result = self.report()
        self.assertEqual([s['observation'] for s in result['samples'][4:8]],
                         ['MissingStart', 'MissingCompletion', 'AmbiguousCompletion', 'CompletionHeaderUnavailable'])
        self.assertTrue(all(s['elapsed_ms'] is None for s in result['samples'][4:8]))
        self.assertFalse(result['observationsComplete'] or result['allSamplesWithinWindow'])
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 0)
        self.logs = {'other': [line.replace(ASSIGNMENT, 'bb'*64) for line in lines(0)]}
        self.assertFalse(self.report()['observationsComplete'])
        self.assertIsNone(self.report()['panel']['dealerQuorumMet'])

    def test_start_window_and_native_sample_flags_must_agree(self):
        original = self.logs['0'][2]
        for old, new in [(TIP, 'cc'*64), ('start_import_epoch=7', 'start_import_epoch=8'),
                         ('exchange_cut_blue=110', 'exchange_cut_blue=111'), ('elapsed_ms=1000', 'elapsed_ms=1000 elapsed_ms=5'),
                         ('completion_blue=81', 'completion_blue=110'), ('contiguous=true', 'contiguous=false')]:
            self.logs['0'][2] = original.replace(old, new)
            with self.subTest(old=old), self.assertRaises(ValueError):
                self.report()
        self.logs['0'][2] = original
        self.logs['0'].reverse()
        with self.assertRaises(ValueError):
            self.report()

    def test_single_view_never_establishes_quorum_or_shortfall(self):
        snapshot = panel([4, 4, 4, 4])
        snapshot['views'] = {'solo': snapshot['views']['0']}
        self.assertEqual(self.report(snapshot)['panel']['state'], 'Unknown')
        snapshot = panel([4, 3, 2, 1])
        snapshot['views']['7']['selectedTip'] = 'aa'*64
        with self.assertRaises(ValueError):
            self.report(snapshot)
        snapshot = panel([4, 3, 2, 1])
        for view in snapshot['views'].values():
            view.update(qualifiedDealers=[0, 1, 2], dealerQuorumMet=True)
        with self.assertRaises(ValueError):
            self.report(snapshot)

    def test_handover_start_and_selected_cut_are_pinned(self):
        self.logs = {node: [line.replace('generation=1', 'generation=5') for line in rows]
                     for node, rows in self.logs.items()}
        self.generation['generation'] = 5
        with self.assertRaises(ValueError):
            self.report()
        self.generation['startBlock'] = ACTIVATION
        self.assertTrue(self.report()['observationsComplete'])
        snapshot = panel([4, 4, 4, 4])
        snapshot['cuts']['150'] = 'aa'*64
        with self.assertRaises(ValueError):
            self.report(snapshot)

    def test_old_logs_preserve_exchange_metrics_without_window_inference(self):
        result = self.report()
        self.assertTrue(result['allSamplesWithinWindow'])
        self.assertFalse(result['windowObservationsComplete'])
        self.assertEqual(result['deadlineUpperBoundMs']['PANEL']['count'], 0)
        self.assertTrue(all(row['window']['observation'] == 'MissingWindow' for row in result['samples']))

    def test_late_window_is_only_an_upper_bound_and_never_a_completion(self):
        self.logs['0'].pop(2)
        self.logs['1'].pop(2)
        for seat in range(4):
            for purpose in ('EXEC', 'PANEL', 'ROLE'):
                row = window(seat, purpose)
                if purpose == 'PANEL' and seat == 0:
                    row = window(0, blue=109, daa=210, completed=23, elapsed=4200)
                    row = row.replace('attempted=0 timeouts=0', 'attempted=8 timeouts=3')
                self.logs[str(seat)].append(row)
        result = self.report()
        self.assertTrue(result['windowObservationsComplete'])
        self.assertFalse(result['observationsComplete'] or result['allSamplesWithinWindow'])
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 2)
        self.assertEqual(result['deadlineUpperBoundMs']['PANEL']['maximum'], 4200)
        a, b = result['samples'][4:6]
        self.assertEqual(a['window']['limitsReached'], ['daa'])
        self.assertEqual(a['window']['remainingAtObservation'], 7)
        self.assertEqual(a['window']['deadlineUpperBoundMs'], 4200)
        self.assertEqual(a['window']['timeouts'], 3)
        self.assertEqual(b['window']['completed'], 30)
        self.assertEqual(b['window']['attempted'], 0)
        self.assertEqual(b['window']['missing_rows'], 57)
        self.assertEqual(b['window']['limitsReached'], ['blue'])
        self.assertEqual(b['window']['deadlineUpperBoundMs'], 1700)
        self.assertIsNone(b['elapsed_ms'])
        self.assertEqual(b['timing'], 'Unknown')
        self.assertIsNone(result['panel']['dealerQuorumMet'])

    def test_ambiguous_missing_and_interrupted_windows_are_excluded(self):
        self.logs['0'].pop(0)
        self.logs['1'].insert(1, self.logs['1'][0])
        for seat in range(4):
            self.logs[str(seat)].append(window(seat))
        self.logs['2'].append(window(2))
        self.logs['3'][-1] = window(3).replace('interrupted=false', 'interrupted=true')
        result = self.report()
        self.assertFalse(result['windowObservationsComplete'])
        self.assertEqual(result['deadlineUpperBoundMs']['PANEL']['count'], 0)
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 2)
        windows = [s['window'] for s in result['samples'][4:8]]
        self.assertEqual([w['observation'] for w in windows],
                         ['MissingStart', 'AmbiguousStart', 'AmbiguousWindow', 'Interrupted'])
        self.assertTrue(all(w['deadlineUpperBoundMs'] is None for w in windows))

    def test_window_requires_exact_closed_schedule_counters_and_local_start(self):
        original = window(0, blue=110)
        self.logs['0'].append(original)
        for old, new in [('blue=110 daa', 'blue=109 daa'), ('cut_blue=110', 'cut_blue=109'),
                         ('release_from_daa=210', 'release_from_daa=209'), ('import=7', 'import=8'),
                         ('completed=30', 'completed=31'), ('timeouts=0', 'timeouts=1'),
                         ('completed=30', 'completed=2 completed=5'), ('interrupted=false', 'interrupted=0'),
                         ('missing_rows=57', 'missing_rows=-1'), ('elapsed_ms=1700', '')]:
            self.logs['0'][-1] = original.replace(old, new)
            with self.subTest(old=old), self.assertRaises(ValueError):
                self.report()
        self.logs['0'][-1] = original
        self.assertEqual(self.report()['deadlineUpperBoundMs']['PANEL']['count'], 1)
        self.logs['1'].append(self.logs['0'].pop())
        with self.assertRaises(ValueError):
            self.report()
        self.logs['0'].insert(0, self.logs['1'].pop())
        with self.assertRaises(ValueError):
            self.report()

    def test_inconsistent_completion_does_not_supply_a_deadline_bound(self):
        self.logs['0'].append(window(0, completed=29))
        self.logs['1'].append(window(1, elapsed=500))
        self.logs['2'].insert(1, window(2))
        self.logs['3'].append(window(3, elapsed=1003))
        result = self.report()
        windows = [s['window'] for s in result['samples'][4:8]]
        self.assertEqual([w['observation'] for w in windows], ['ConflictingCompletion']*3 + ['Observed'])
        self.assertEqual(result['deadlineUpperBoundMs']['PANEL']['count'], 1)
        self.assertEqual(result['usableElapsedMs']['PANEL']['count'], 4)

    def test_independent_ready_cuts_do_not_confirm_joint_preparation(self):
        observed = []
        for purpose in ('EXEC', 'PANEL', 'ROLE'):
            snapshot = ready_view([4, 3, 3, 1], purpose)
            snapshot['blue'] += 1
            # Only this purpose's schedule and own selected history are available.
            proposal = dict(rounds={purpose: self.proposal['rounds'][purpose]})
            result = vss.ready_snapshot(self.generation, proposal, purpose, snapshot)
            self.assertEqual(result['purpose'], purpose)
            self.assertEqual(result['readyHolders'], [4, 3, 3, 1])
            self.assertEqual(result['qualifiedDealers'], [0, 1, 2])
            self.assertEqual(result['state'], 'QuorumMet')
            self.assertTrue(result['dealerQuorumMet'])
            self.assertFalse(result['jointPreparationConfirmed'])
            self.assertEqual(result['matchingPeers'], 8)
            observed.append((result['selected'], result['blue']))
            if purpose == 'PANEL':
                self.assertEqual(self.report(snapshot)['panel'], result)
        self.assertEqual(len(set(observed)), 3)
        self.assertFalse(self.report()['jointPreparationConfirmed'])

    def test_unknown_shortfall_and_partial_views_remain_distinct(self):
        self.assertEqual(self.report()['panel'], dict(state='Unknown', qualifiedDealers=None, dealerQuorumMet=None))
        for purpose in ('EXEC', 'ROLE'):
            snapshot = ready_view([4, 3, 2, 0], purpose)
            snapshot['views'] = {str(i): snapshot['views'][str(i)] for i in range(4)}
            result = vss.ready_snapshot(self.generation, self.proposal, purpose, snapshot)
            self.assertEqual(result['state'], 'InsufficientQualifiedDealers')
            self.assertEqual(result['qualifiedDealers'], [0, 1])
            self.assertFalse(result['dealerQuorumMet'] or result['jointPreparationConfirmed'])
            snapshot['views'].pop('3')
            for missing in (None, snapshot):
                result = vss.ready_snapshot(self.generation, self.proposal, purpose, missing)
                self.assertEqual(result['state'], 'Unknown')
                self.assertIsNone(result['dealerQuorumMet'])
                self.assertIsNone(result['qualifiedDealers'])
                self.assertFalse(result['jointPreparationConfirmed'])

    def test_ready_scope_schedule_and_all_observers_are_bound(self):
        with self.assertRaises(ValueError):
            vss.ready_snapshot(self.generation, self.proposal, 'OTHER', None)
        for purpose in ('EXEC', 'ROLE'):
            for change in ('wrong round', 'early', 'other tip', 'other assignment', 'mixed peers',
                           'other VSS end', 'other Ready cut', 'reported quorum', 'ambiguous cut'):
                snapshot = ready_view([4, 3, 2, 0], purpose)
                blue = snapshot['blue']
                generation = self.generation
                if change == 'wrong round':
                    for view in snapshot['views'].values():
                        view['roundRef'] = panel([4, 3, 2, 0])['views']['0']['roundRef']
                elif change == 'early':
                    snapshot['blue'] -= 1
                elif change == 'other tip':
                    snapshot['selected'] = TIP
                elif change == 'other assignment':
                    generation = dict(generation, assignment='ab'*64)
                elif change == 'mixed peers':
                    snapshot['views']['7']['selectedTip'] = TIP
                elif change == 'other VSS end':
                    snapshot['cuts'][str(blue-10)] = TIP
                elif change == 'other Ready cut':
                    snapshot['cuts'][str(blue)] = TIP
                elif change == 'reported quorum':
                    for view in snapshot['views'].values():
                        view.update(qualifiedDealers=[0, 1, 2], dealerQuorumMet=True)
                elif change == 'ambiguous cut':
                    snapshot['cuts'][blue] = snapshot['cuts'][str(blue)]
                with self.subTest(purpose=purpose, change=change), self.assertRaises(ValueError):
                    vss.ready_snapshot(generation, self.proposal, purpose, snapshot)
