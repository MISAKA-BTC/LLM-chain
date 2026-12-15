import json
import unittest

from palw_holder_metrics import TCP, describe, report, resource_row


class HolderMetricsTests(unittest.TestCase):
    def test_nearest_rank_and_unobserved(self):
        self.assertEqual(describe(list(range(100, 0, -1))), dict(count=100, p50=50, p95=95, p99=99, maximum=100))
        self.assertIsNone(describe([])['p99'])
        self.assertEqual(describe([0])['p99'], 0)

    def test_waiting_and_cutoffs_do_not_shorten_or_inflate_completed_samples(self):
        samples = [('queue_us', 1), ('waiting_scan_count', 1), ('waiting_scan_count', 1),
                   ('queue_to_ready_us', 20), ('queue_to_submit_us', 40),
                   ('queue_to_ready_censored_us', 200), ('epoch_changed_count', 1),
                   ('submit_to_selected_censored_us', 300), ('shutdown_count', 1),
                   ('invalid_scan_count', 1), ('scan_error_count', 1)]
        data = report([f'palw-holder-sample-v1 metric=minimal_{name} value={value}' for name, value in samples])['metrics']
        self.assertEqual(data['minimal_waiting_scan_count']['count'], 2)
        self.assertEqual(data['minimal_queue_to_ready_us']['p99'], 20)
        self.assertEqual(data['minimal_queue_to_submit_us']['p99'], 40)
        self.assertEqual(data['minimal_submit_to_selected_censored_us']['maximum'], 300)
        self.assertIsNone(data['minimal_submit_to_selected_us']['p50'])

    def test_missed_dispatch_observation_is_not_a_submit(self):
        data = report(['palw-holder-sample-v1 metric=holder_submit_observation_missed_count value=1'])['metrics']
        self.assertEqual(data['holder_submit_observation_missed_count']['count'], 1)
        self.assertEqual(data['minimal_submit_attempt']['count'], 0)

    def test_poll_and_separate_waits(self):
        rows = [
            'DEBUG tb1-successor-poll-v1 view=None windows=None start_gap_us=None total_us=9 ok=false '
            'stages_us=[("selected-view", 0), ("court-confirmed-relay", 3), ("gc2-poll", 6)]',
            'DEBUG palw-holder-sample-v1 metric=authority_missing value=1',
            'DEBUG palw-holder-sample-v1 metric=minimal_queue_us value=7',
            'DEBUG palw-holder-sample-v1 metric=minimal_submit_attempt value=1',
            'DEBUG palw-holder-sample-v1 metric=minimal_submit_attempt value=1',
            'DEBUG palw-holder-sample-v1 metric=minimal_submit_to_selected_us value=980',
        ]
        result = report(rows)
        metrics = result['metrics']
        self.assertEqual(result['events']['poll_failed'], 1)
        self.assertEqual(metrics['stage.selected-view_us']['p99'], 0)
        self.assertEqual(metrics['stage.court-confirmed-relay_us']['p95'], 3)
        self.assertEqual(metrics['stage.gc2-poll_us']['p99'], 6)
        self.assertIsNone(metrics['start_gap_us']['p99'])
        self.assertIsNone(metrics['authority_wait_us']['p99'])
        self.assertEqual(metrics['minimal_queue_us']['p99'], 7)
        self.assertEqual(metrics['minimal_submit_attempt']['count'], 2)
        self.assertEqual(metrics['minimal_submit_to_selected_us']['count'], 1)
        self.assertEqual(metrics['minimal_submit_to_selected_us']['p99'], 980)

    def test_vss_and_transfer_scope(self):
        rows = [f'[palw-tb1-holder] VSS exchange complete assignment=x elapsed_ms={n} '
                f'start_tip=y sample_usable={ok} transfers_contiguous=true'
                for n, ok in [(4, 'true'), (999, 'false')]]
        rows.append(json.dumps(dict(event=TCP, completed=False, tcpStreamReadBytes=0,
                                    tcpStreamWrittenBytes=3, elapsedMicros=55, peer='private')))
        summary = report(rows)
        self.assertNotIn('private', json.dumps(summary))
        self.assertEqual(summary['events']['vss_excluded'], 1)
        self.assertEqual(summary['metrics']['vss_ms']['maximum'], 4)
        self.assertEqual(summary['metrics']['archive.failed_us']['p95'], 55)
        self.assertIsNone(summary['metrics']['archive.completed_us']['p95'])

    def test_metrics_rpc_initial_snapshot_and_missing_storage(self):
        class Fake:
            def call(self, name, params):
                self.called = name
                return dict(processMetrics=dict(coreNum=self.cores, cpuUsage=0, fdNum=10),
                            storageMetrics=dict(storageSizeBytes=0),
                            consensusMetrics=dict(nodeDatabaseBlocksCount=231, networkMempoolSize=0))

        rpc = Fake()
        rpc.cores = 0
        first = resource_row(rpc)
        self.assertEqual(rpc.called, 'getMetrics')
        self.assertNotIn('cpuUsage', first['values'])
        rpc.cores = 4
        metrics = report([json.dumps(resource_row(rpc))])['metrics']
        self.assertEqual(metrics['cpuUsage']['p95'], 0)
        self.assertEqual(metrics['nodeDatabaseBlocksCount']['p99'], 231)
        self.assertIsNone(metrics['storageSizeBytes']['p95'])
        self.assertEqual(metrics['networkMempoolSize']['p95'], 0)

    def test_corrupt_samples(self):
        for line in ('palw-holder-sample-v1 metric=authority_wait_us value=-1',
                     'tb1-successor-poll-v1 view=None', '{"event":"paid-archive-tcp-attempt-v1"}'):
            with self.assertRaises(ValueError):
                report([line])


if __name__ == '__main__':
    unittest.main()
