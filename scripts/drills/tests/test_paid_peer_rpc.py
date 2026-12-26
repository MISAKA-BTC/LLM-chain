from pathlib import Path
import socket
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from misaka_wrpc_json import PaidPeerRpc


class PaidPeerRpcTests(unittest.TestCase):
    def test_large_split_rpc_keeps_the_next_frame(self):
        from misaka_wrpc_json import WsRpc
        import struct
        client = WsRpc.__new__(WsRpc)
        large = b"abcd" * 65537
        following = b"\x81\x02ok"
        client.buf = b"\x81\x7f" + struct.pack("!Q", len(large)) + large[:3]
        pieces = [large[i:i+127] for i in range(3, len(large), 127)]
        pieces[-1] += following
        client.sock = Mock()
        client.sock.recv.side_effect = pieces
        self.assertEqual(client._recv_frame(), (1, large))
        self.assertEqual(client._recv_frame(), (1, b"ok"))
        self.assertEqual(client.buf, b"")

    def test_short_rpc_read_rejects_truncation(self):
        from misaka_wrpc_json import WsRpc
        client = WsRpc.__new__(WsRpc)
        client.buf = b"\x81\x03"
        client.sock = Mock()
        client.sock.recv.side_effect = [b"x", b""]
        with self.assertRaisesRegex(RuntimeError, "closed"):
            client._recv_frame()

    def test_floor_turn_only_extends_for_winner_on_exact_parent(self):
        from tempfile import TemporaryDirectory
        import os
        from types import SimpleNamespace
        from paid_qf1_bootstrap import PaidBootstrap

        for win in (False, True):
            with self.subTest(win=win), TemporaryDirectory() as work:
                directory = Path(work)
                permit = directory / 'floor-parent'
                offer = directory / 'floor-parent.parent.offer'
                finishing = directory / 'floor-parent.parent.finishing'
                paid = Mock(deadline=100, job={'floor_seconds_per_turn': 1})
                timer = iter(range(100))
                def observe(clients, expected):
                    if offer.exists():
                        self.assertEqual(permit.read_text(), 'parent')
                        if win:
                            os.link(offer, finishing)
                        return {'sink': 'parent'}
                    self.assertFalse(permit.exists())
                    self.assertTrue(win and finishing.exists())
                    return {'sink': 'child'}
                with patch('paid_qf1_bootstrap.monotonic', side_effect=lambda: next(timer) * .6), patch(
                    'paid_qf1_bootstrap.agreed', side_effect=observe
                ), patch('paid_qf1_bootstrap.sleep'):
                    selected = PaidBootstrap.floor_turn(paid, SimpleNamespace(directory=directory), [], {}, {'sink': 'parent'})
                self.assertEqual(selected, {'sink': 'child'} if win else None)
                self.assertEqual(list(directory.iterdir()), [])

    def test_waits_for_all_paid_peers_before_opening_a_turn(self):
        import time
        from tb1_ready_peers import paid_turn_parent
        paid = Mock(deadline=time.monotonic() + 100)
        synchronize = Mock()
        sinks = ['a', 'b', 'a', 'b', 'b', 'b']
        with patch('tb1_ready_peers.chain_identity', side_effect=[({'sink': s}, None) for s in sinks]), \
                patch('tb1_ready_peers.time.sleep'):
            parent = paid_turn_parent(paid, [1, 2, 3], {}, synchronize)
        self.assertEqual(parent, {'sink': 'b'})
        synchronize.assert_called_once_with([{'sink': s} for s in sinks[:3]])
        self.assertEqual(paid.check.call_count, 2)

    def test_timed_out_identity_read_uses_a_new_socket(self):
        first, second = Mock(), Mock()
        first.call.side_effect = socket.timeout()
        second.call.return_value = {'sink': 'tip'}
        with patch('misaka_wrpc_json.WsRpc', side_effect=[first, second]):
            peer = PaidPeerRpc('localhost', 1)
            self.assertEqual(peer.call('getBlockDagInfo'), {'sink': 'tip'})
            first.close.assert_called_once()
            second.call.assert_called_once_with('getBlockDagInfo', None)
            peer.close()
            second.close.assert_called_once()

    def test_timed_out_state_page_rereads_the_same_block_and_offset(self):
        first, retry = Mock(), Mock()
        first.call.side_effect = socket.timeout()
        page = dict(blockHash='pinned', offset=262144, limitBytes=262144)
        with patch('misaka_wrpc_json.WsRpc', side_effect=[first, retry]):
            peer = PaidPeerRpc('localhost', 1)
            self.assertIs(peer.call('getPalwStateCarriage', page), retry.call.return_value)
            first.close.assert_called_once()
            retry.call.assert_called_once_with('getPalwStateCarriage', page)
            peer.close()

    def test_uncertain_submission_is_never_repeated(self):
        with patch('misaka_wrpc_json.WsRpc') as create:
            create.return_value.call.side_effect = socket.timeout()
            peer = PaidPeerRpc('localhost', 1)
            with self.assertRaises(socket.timeout):
                peer.call('submitBlock', {'block': 'signed'})
            create.assert_called_once()
            create.return_value.call.assert_called_once()

    def test_paid_volume_report_latches_pressure_after_space_returns(self):
        import json
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace
        from paid_qf1_bootstrap import PaidBootstrap

        with TemporaryDirectory() as directory:
            root = Path(directory)
            job = root / 'job.json'
            fields = dict(artifact=str(job), tokenizer=str(job), job=str(job), limits={}, price_limits={},
                          decode_limit=1, max_leaves=1, deadline_exclusive=100, quote_deadline=100,
                          timeout=10, max_blocks=10, fee_cap=1, node_cap_bytes=100,
                          min_free_bytes=40, max_growth_bytes=30)
            job.write_text(json.dumps(fields))
            space = SimpleNamespace(free=100)
            with patch('paid_qf1_bootstrap.shutil.disk_usage', return_value=space):
                paid = PaidBootstrap(job, root / 'trial')
                with self.assertRaisesRegex(RuntimeError, 'original failure'):
                    with paid.monitor_volume():
                        space.free = 70
                        with self.assertRaisesRegex(ValueError, 'growth-cap'):
                            paid.check()
                        space.free = 39
                        paid.observe_volume()
                        space.free = 120
                        with self.assertRaisesRegex(ValueError, 'growth-cap'):
                            paid.check()
                        raise RuntimeError('original failure')
            self.assertEqual(json.loads((paid.work / 'paid-volume.json').read_text()), dict(
                startFreeBytes=100, lowestObservedFreeBytes=39, endFreeBytes=120, peakObservedGrowthBytes=61,
                minimumFreeBytes=40, growthBudgetBytes=30, firstStopReason='growth-cap'))

    def test_capacity_observation_timeout_keeps_budget_guard_active(self):
        from paid_qf1_bootstrap import PaidBootstrap
        paid = Mock(max_total_blue=800, next_storage_sample=0)
        paid.sample_storage.side_effect = socket.timeout()
        with patch('paid_qf1_bootstrap.block_read', return_value={'header': {'blueScore': 450, 'daaScore': 225}}):
            for _ in range(2):
                PaidBootstrap.check_head(paid, [Mock()], {'sink': 'fixture'})
        paid.sample_storage.assert_called_once()
        self.assertEqual(paid.check.call_count, 2)

    def test_storage_report_preserves_simultaneous_peak_across_gc(self):
        import json
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace
        from paid_qf1_bootstrap import PaidBootstrap

        with TemporaryDirectory() as work:
            paid = SimpleNamespace(work=Path(work), peak_managed_sample=None, maturity_baseline=None,
                                   plan=dict(genesisMs=0, windows=[[0, 1, 2], [3, 4, 5]]), deadline=1000)
            for daa, sizes in enumerate(([2, 3, 4], [1, 6, 5], [8, 1, 1]), start=1):
                tip = str(daa)
                cut = dict(volumeFreeBytes=500, nodes=[dict(managedAllocatedBytes=n) for n in sizes])
                ready = dict(generation=tip, sinkDaa=daa, stop='insufficientWork',
                             blocking=dict(block='first', blue=1, daa=0, evidence=dict(maturedFacts=0),
                                           waits=[dict(kind='insufficientWork', have='0', need='1')]),
                             finalized=dict(pruningPoint='genesis', pruningBlue=0, wait=dict(kind='noSafePrefix')))
                with patch('paid_live_launch.storage_cut', return_value=cut), patch(
                    'paid_qf1_bootstrap.settlement_at_acceptance', return_value=dict(nativeReadiness=ready, safeFrontierDaa=0)
                ):
                    self.assertTrue(PaidBootstrap.sample_storage(paid, [Mock()] * 3, tip, dict(blueScore=daa, daaScore=daa, timestamp=daa*1000)))
            report = json.loads((paid.work / 'maturity-storage.json').read_text())
            self.assertEqual(report['daa'], 3)
            projection = report['panelReleaseProjection']
            self.assertEqual(projection['observedFromTimestampMs'], 1000)
            self.assertEqual(projection['observedChainMsPerDaa'], 1000)
            self.assertEqual(projection['projectedChainMsFromObservation'], 1000)
            self.assertEqual(report['nativeReadiness'], ready)
            self.assertEqual(report['blockingBlock'], 'first')
            self.assertEqual(report['waits'], ['insufficientWork'])
            self.assertEqual(report['peakSampledManagedAllocation'],
                             dict(tip='2', daa=2, totalBytes=12, peerBytes=[1, 6, 5]))

    def test_maturity_projection_separates_runtime_and_chain_clock(self):
        from paid_qf1_bootstrap import panel_maturity_projection
        plan = dict(genesisMs=1000, windows=[[1, 3, 9], [10, 50, 60]])
        header = dict(daaScore=20, timestamp=5000)
        projection = panel_maturity_projection(plan, header, 10, 60, 90, 6000, baseline_timestamp=4000)
        self.assertEqual(projection['projectedRunSeconds'], 180)
        self.assertEqual(projection['projectedChainMs'], 6000)
        self.assertEqual(projection['availableChainMs'], 91000)
        self.assertEqual(projection['optimisticTickSpanMs'], 29 * 120_000)
        self.assertEqual(projection['optimisticTickShortfallMs'], 29 * 120_000 - 91_000)
        for daa in (49, 50, 51):
            near = panel_maturity_projection(plan, dict(header, daaScore=daa), 20, 0, 0, 5000)
            self.assertEqual((near['optimisticTickSpanMs'], near['optimisticTickShortfallMs']), (0, 0))
        self.assertEqual(projection['observedChainMsPerDaa'], 100)
        self.assertEqual(projection['projectedChainMsFromObservation'], 3000)
        self.assertEqual(projection['maxChainMsPerRemainingDaa'], 91000 / 30)
        for first_daa, timestamp in ((20, 4000), (21, 4000), (10, 5000), (10, 5100)):
            sample = panel_maturity_projection(plan, header, first_daa, 60, 90, 6000, baseline_timestamp=timestamp)
            self.assertIsNone(sample['observedChainMsPerDaa'])
            self.assertIsNone(sample['projectedChainMsFromObservation'])
        self.assertIsNone(panel_maturity_projection(plan, header, 20, 4, 0, 6000)['projectedRunSeconds'])
