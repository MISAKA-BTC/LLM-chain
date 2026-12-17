import unittest

from testnet12_ibd_rpc import METHODS, summarize


def row(n):
    values = [dict(networkId='testnet-12', isSynced=False), dict(network='testnet-12', pruningPointHash='p'),
              dict(genesisHash='g', consensusParamsId='i', consensusScheduleId='s', importSessionAvailable=True,
                   pruningImportStable=True, importSessionPhase='idle', importSessionEpoch=1, importSessionPoint=''),
              dict(isSynced=False), dict(storageMetrics=dict(storageSizeBytes=0), consensusMetrics=dict(
                  nodeBodiesProcessedCount=n+10, nodeChainBlocksProcessedCount=n, networkVirtualDaaScore=100))]
    t = 1000 * n + 1
    return dict(pid=11, startTicks=22, round=n, probes={
        name: dict(start=t, startCall=t+10, end=t+11+n, values=v, missing=[])
        for name, v in zip(METHODS, values, strict=True)})


def report(*rows, expected=2):
    return summarize(rows, expected=expected, pid=11, start_ticks=22, pin=dict(genesis='g', params='i', schedule='s'))


class IbdRpc(unittest.TestCase):
    def test_nearest_rank_excludes_handshake_and_separates_stable_daa(self):
        result = report(*(row(i) for i in range(100)), expected=100)
        self.assertEqual(result['completeRpcNs']['getSyncStatus']['p99'], 99)
        self.assertEqual(result['allFiveCallsOverlapped'], 100)
        self.assertTrue(result['completeMeasurements'])
        self.assertEqual(result['lastMetrics'], dict(bodies=109, chain=99, virtualDaa=100))

    def test_dropped_round_timeout_missing_sample_and_measured_zero(self):
        a, b = row(0), row(1)
        b['probes']['getMetrics']['values'].pop('storageMetrics')
        b['probes']['getMetrics']['missing'] = ['storageMetrics']
        b['probes']['getSyncStatus'] = dict(start=1001, end=2200, error='TimeoutError')
        result = report(a, b, expected=3)
        self.assertEqual(result['missingRounds'], 1)
        self.assertEqual(result['errors'], {'getSyncStatus': 1})
        self.assertEqual(result['completeRpcNs']['getSyncStatus']['count'], 1)
        self.assertEqual(result['incompleteFields'], {'getMetrics': 1})
        self.assertEqual((result['zeroStorage'], result['unmeasuredStorage']), (1, 1))
        self.assertEqual(result['allFiveCallsOverlapped'], 1)

    def test_body_replay_requires_committed_import(self):
        for patch in (dict(importSessionEpoch=0), dict(importSessionPoint='pending'), dict(importSessionPoint=None)):
            a = row(0)
            a['probes']['getPalwNodeStatus']['values'].update(patch)
            with self.subTest(change=patch), self.assertRaises(ValueError):
                report(a, expected=1)
        a = row(0)
        status = a['probes']['getPalwNodeStatus']
        del status['values']['importSessionPoint']
        status['missing'] = ['importSessionPoint']
        result = report(a, expected=1)
        self.assertFalse(result['completeMeasurements'])
        self.assertEqual(result['importEpochs'], [])

    def test_mismatched_sync_is_retained(self):
        a = row(0)
        a['probes']['getSyncStatus']['values']['isSynced'] = True
        result = report(a)
        self.assertEqual((result['bothSyncedRounds'], result['differingSyncRounds']), (0, 1))

    def test_missing_or_null_observations_do_not_count_as_success(self):
        a = row(0)
        a['probes']['getServerInfo']['values']['isSynced'] = True
        a['probes']['getSyncStatus'].update(missing=['isSynced'], values={})
        a['probes']['getMetrics']['values']['storageMetrics'] = None
        result = report(a, expected=1)
        self.assertFalse(result['completeMeasurements'])
        self.assertEqual((result['bothSyncedRounds'], result['missingSyncPairs']), (0, 1))
        self.assertEqual(result['completeRpcNs']['getMetrics']['count'], 0)
        self.assertEqual(result['unmeasuredStorage'], 1)
        self.assertEqual(result['zeroStorage'], 0)

    def test_no_successes_or_truncated_file(self):
        a = row(0)
        self.assertFalse(report(a)['completeMeasurements'])
        for obs in a['probes'].values():
            obs.update(error='TimeoutError')
        result = report(a, expected=1)
        self.assertFalse(result['completeMeasurements'])
        self.assertEqual(result['errors'], dict.fromkeys(METHODS, 1))
        self.assertIsNone(result['firstMetrics'])

    def test_no_mixed_runs_or_counter_resets(self):
        for field, value in [('pid', 12), ('startTicks', 33), ('round', True), ('round', 0)]:
            with self.assertRaises(ValueError):
                report(row(0), row(1) | {field: value})
        for method, field, value in [('getPalwNodeStatus', 'importSessionEpoch', 2),
                                     ('getPalwNodeStatus', 'genesisHash', 'other'), ('getSyncStatus', 'isSynced', 0),
                                     ('getMetrics', 'storageMetrics', {'storageSizeBytes': False}),
                                     ('getMetrics', 'consensusMetrics', dict(nodeBodiesProcessedCount=0,
                                      nodeChainBlocksProcessedCount=2, networkVirtualDaaScore=3))]:
            b = row(1)
            b['probes'][method]['values'][field] = value
            with self.assertRaises(ValueError):
                report(row(0), b)
