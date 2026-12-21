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


def panel(counts):
    end = dict(anchor='66'*64, transcriptRoot='77'*64)
    ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes.fromhex(ASSIGNMENT)+(1).to_bytes(8, 'little'))
    dealers = [dict(dealer=i, readyHolders=list(range(n)), vssEnd=end) for i, n in enumerate(counts)]
    qualified = [i for i, n in enumerate(counts) if n >= 3]
    view = dict(purpose='PANEL', roundRef=ref.hexdigest(), selectedTip='88'*64, readyCut='99'*64, dealers=dealers,
                qualifiedDealers=qualified, dealerQuorumMet=len(qualified) >= 3)
    return dict(selected=view['selectedTip'], blue=150, cuts={'140': end['anchor'], '150': view['readyCut']},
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
