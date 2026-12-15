import contextlib
import io
import json
from pathlib import Path
import sys
import threading
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_prune_timing as timing


REPLIES = {
    'getServerInfo': dict(isSynced=False, virtualDaaScore=30485),
    'getBlockDagInfo': dict(virtualDaaScore=30486),
    'getPalwNodeStatus': dict(draws=0, importSessionAvailable=True, pruningImportStable=False, producerReason='private'),
    'getMetrics': dict(processMetrics=dict(residentSetSize=123)),
    'getPalwClassEconomics': dict(available=True, tipDaa=30485, prefillDraw=False),
    'getPalwFenceSchedule': dict(available=True, found=False, nowDaa=30485, viewJson='private'),
}


class Peer:
    def __init__(self, answer):
        self.answer = answer
        self.calls = []
        self.closed = False

    def call(self, method, params):
        self.calls.append((method, params))
        return self.answer(method)

    def close(self):
        self.closed = True


class PruneTiming(unittest.TestCase):
    def test_concurrent_separate_loopback_connections_and_minimal_output(self):
        meeting = threading.Barrier(6, timeout=2)
        peers = []

        def answer(method):
            meeting.wait()
            return REPLIES[method]

        def factory(**kwargs):
            self.assertEqual(kwargs, dict(host='127.0.0.1', port=41234, timeout=6))
            peer = Peer(answer)
            peers.append(peer)
            return peer

        with patch.object(timing.time, 'time_ns', return_value=7):
            report = timing.observe(41234, factory)
        self.assertTrue(report['observationsComplete'])
        self.assertTrue(report['diagnosticOnly'])
        self.assertFalse(report['qualification'])
        self.assertNotIn('private', json.dumps(report))
        self.assertEqual(len(peers), 6)
        self.assertTrue(all(p.closed and len(p.calls) == 1 for p in peers))
        requests = dict(p.calls[0] for p in peers)
        self.assertEqual(set(requests), set(REPLIES))
        self.assertEqual(requests.pop('getMetrics'), dict(processMetrics=True, connectionMetrics=False,
                         bandwidthMetrics=False, consensusMetrics=False, storageMetrics=False, customMetrics=False))
        self.assertEqual(requests.pop('getPalwFenceSchedule'), dict(view='tb1-successor-ready', key='ROLE/selected'))
        self.assertTrue(all(p == {} for p in requests.values()))
        rows = report['methods']
        self.assertIs(rows['getPalwFenceSchedule']['summary']['found'], False)
        self.assertIs(rows['getServerInfo']['summary']['isSynced'], False)
        for row in rows.values():
            self.assertLessEqual(row['connect']['endMonotonicNs'], row['rpc']['startMonotonicNs'])
            for part in (row['connect'], row['rpc']):
                self.assertEqual((part['startUtcNs'], part['endUtcNs']), (7, 7))
                self.assertEqual(part['elapsedNs'], part['endMonotonicNs'] - part['startMonotonicNs'])
                self.assertGreaterEqual(part['elapsedNs'], 0)

    def test_partial_failure_is_nonzero_and_never_prints_exception_or_view(self):
        def answer(method):
            if method == 'getPalwClassEconomics':
                return dict(available=False, reason='private')
            if method == 'getPalwNodeStatus':
                raise TimeoutError('private')
            if method == 'getBlockDagInfo':
                raise ConnectionResetError('private')
            if method == 'getServerInfo':
                raise RuntimeError('private')
            if method == 'getMetrics':
                return dict(processMetrics={'residentSetSize': True})
            return REPLIES[method]

        output = io.StringIO()
        with patch.object(timing, 'WsRpc', lambda **kw: Peer(answer)), contextlib.redirect_stdout(output):
            self.assertEqual(timing.main(['--port', '41234']), 1)
        self.assertNotIn('private', output.getvalue())
        rows = json.loads(output.getvalue())['methods']
        self.assertEqual(rows['getPalwClassEconomics']['summary'], dict(available=False))
        self.assertEqual({m: r['outcome'] for m, r in rows.items()}, dict(
            getPalwClassEconomics='unavailable', getPalwNodeStatus='timeout', getBlockDagInfo='transport_error',
            getServerInfo='rpc_or_frame_error', getMetrics='invalid_response', getPalwFenceSchedule='ok'))

    def test_missing_or_invalid_import_capability_is_not_a_status_sample(self):
        method = 'getPalwNodeStatus'
        status = dict(REPLIES[method])
        del status['importSessionAvailable']
        self.assertEqual(timing.summarize(method, status), ('invalid_response', {}))
        for malformed in (0, 1, None, 'true'):
            self.assertEqual(timing.summarize(method, dict(status, importSessionAvailable=malformed)), ('invalid_response', {}))
        self.assertEqual(timing.summarize(method, dict(status, importSessionAvailable=False))[0], 'unavailable')

    def test_connection_failure_has_no_rpc_sample(self):
        for error, outcome in ((ConnectionRefusedError, 'transport_error'), (TimeoutError, 'timeout')):
            def refused(**kwargs):
                raise error('private')

            report = timing.observe(1, refused)
            self.assertFalse(report['observationsComplete'])
            for row in report['methods'].values():
                self.assertEqual(row['connect']['outcome'], outcome)
                self.assertIsNone(row['rpc'])

    def test_phase_deadline_even_if_receive_does_not_time_out(self):
        release = threading.Event()

        def answer(method):
            if method == 'getPalwNodeStatus':
                release.wait(3)
            return REPLIES[method]

        try:
            with patch.object(timing, 'TIMEOUT', 0.5):
                report = timing.observe(41234, lambda **kw: Peer(answer))
            self.assertFalse(report['observationsComplete'])
            rows = report['methods']
            self.assertEqual(rows['getPalwNodeStatus']['rpc']['outcome'], 'timeout')
            self.assertEqual(sum(r['outcome'] == 'ok' for r in rows.values()), 5)
        finally:
            release.set()

    def test_requires_explicit_port_and_has_no_remote_option(self):
        with patch.object(timing, 'WsRpc') as factory, contextlib.redirect_stderr(io.StringIO()):
            for args in ([], ['--port', '0'], ['--port', '65536'], ['--port', '123', '--host', 'example.invalid']):
                with self.assertRaises(SystemExit):
                    timing.main(args)
            factory.assert_not_called()
