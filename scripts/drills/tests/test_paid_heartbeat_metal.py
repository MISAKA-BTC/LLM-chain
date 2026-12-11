import importlib.util
import json
from pathlib import Path
import struct
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock


spec = importlib.util.spec_from_file_location('heartbeat_worker', Path(__file__).resolve().parents[1] / 'tfo3-heartbeat-metal/worker.py')
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class PaidHeartbeatMetal(unittest.TestCase):
    def test_work_batches_keep_contiguous_nonce_range_and_verify_the_cpu_digest(self):
        for difficulty, requested, limit, counts in (
            (12, 1 << 18, 16389, [16384, 5]),
            (12, 32, 34, [32, 2]),
            (24, 1 << 18, 262149, [262144, 5]),
        ):
            with self.subTest(difficulty=difficulty, requested=requested), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                work = dict(version=1, network='testnet-12', algo=8, prehash='12'*64, timestamp=42, bits=553648127, workLog2=difficulty)
                (directory / 'work.json').write_text(json.dumps(work))
                raw, first, final = worker.inputs(work)
                gpu = Mock()
                exchanges = []

                def respond(size):
                    self.assertEqual(size, 68)
                    packet, = gpu.stdin.write.call_args.args
                    start, count, target = struct.unpack_from('<QII', packet)
                    self.assertEqual((target, packet[16:]), (difficulty, raw))
                    exchanges.append((start, count))
                    return struct.pack('<I', 0xffffffff) + worker.digest(first, final, start)

                gpu.stdout.read.side_effect = respond
                args = SimpleNamespace(dir=directory, seconds=60, batch=requested, hash_limit=limit)
                self.assertEqual(worker.drive(gpu, args)['hashes'], limit)
                base = 1 << 63
                self.assertEqual(exchanges, [(base, counts[0]), (base + counts[0], counts[1])])


    def test_each_native_template_restarts_above_the_cpu_range(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            work = dict(version=1, network='testnet-12', algo=8, prehash='12'*64, timestamp=42, bits=553648127, workLog2=24)
            path = directory / 'work.json'
            path.write_text(json.dumps(work))
            gpu = Mock()

            def respond(size):
                packet, = gpu.stdin.write.call_args.args
                start, count, target = struct.unpack_from('<QII', packet)
                self.assertEqual((start, count, target), (1 << 63, 32, 24))
                raw, first, final = worker.inputs(work)
                self.assertEqual(packet[16:], raw)
                work['timestamp'] += 1
                path.write_text(json.dumps(work))
                return struct.pack('<I', 0xffffffff) + worker.digest(first, final, start)

            gpu.stdout.read.side_effect = respond
            args = SimpleNamespace(dir=directory, seconds=10, batch=32, hash_limit=64)
            self.assertEqual(worker.drive(gpu, args)['hashes'], 64)
            self.assertEqual(gpu.stdout.read.call_count, 2)

    def test_live_winner_keeps_the_24_bit_target_and_full_unsigned_nonce(self):
        # First 24-bit solution from an independent CPU scan of this test header.
        offset = 9078651
        expected = ('db7b320bf1d3d513b4cbe11b8809fff2e233388eecca3571b22dd7a0c04a9d71'
                    '3d64bc32fa896303d3dd236963cc6fd21f5c65f60824724f1d1c003214000000')
        work = dict(version=1, network='testnet-12', algo=8, prehash='12'*64, timestamp=42, bits=553648127, workLog2=24)
        raw, first, final = worker.inputs(work)
        base = 1 << 63
        self.assertEqual(worker.digest(first, final, base + offset).hex(), expected)
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            (directory / 'work.json').write_text(json.dumps(work))
            gpu = Mock()

            def respond(size):
                packet, = gpu.stdin.write.call_args.args
                start, count, target = struct.unpack_from('<QII', packet)
                self.assertEqual((target, packet[16:]), (24, raw))
                index = base + offset - start
                return struct.pack('<I', index if 0 <= index < count else 0xffffffff) + worker.digest(first, final, start)

            gpu.stdout.read.side_effect = respond
            args = SimpleNamespace(dir=directory, seconds=10, batch=1 << 18, hash_limit=offset + 1)
            result = worker.drive(gpu, args)
            self.assertEqual(result['hashes'], offset + 1)
            self.assertEqual(result['winningBatches'], 1)
            self.assertEqual(result['firstWinner']['digest'], expected)
            self.assertEqual((directory / 'nonce.le64').read_bytes(), struct.pack('<Q', base + offset))

    def test_live_worker_rejects_wrong_sample_weak_target_and_out_of_range_winner(self):
        work = dict(version=1, network='testnet-12', algo=8, prehash='12'*64, timestamp=42, bits=553648127, workLog2=24)
        _, first, final = worker.inputs(work)
        sample = worker.digest(first, final, 1 << 63)
        # This nonce meets 12 bits only. It must fail the original 24-bit check.
        weak = int.from_bytes(worker.digest(first, final, (1 << 63) + 9877), 'little')
        self.assertEqual(weak >> 500, 0)
        self.assertNotEqual(weak >> 488, 0)
        for index, proof, reason in [(0xffffffff, bytes(64), 'first-nonce'), (9877, sample, '24-bit'), (10000, sample, '24-bit')]:
            with self.subTest(index=index), tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                (directory / 'work.json').write_text(json.dumps(work))
                gpu = Mock()
                gpu.stdout.read.return_value = struct.pack('<I', index) + proof
                args = SimpleNamespace(dir=directory, seconds=10, batch=10000, hash_limit=10000)
                with self.assertRaisesRegex(ValueError, reason):
                    worker.drive(gpu, args)
                self.assertFalse((directory / 'nonce.le64').exists())

    def test_direct_call_is_bounded_and_offline_benchmark_keeps_its_vector(self):
        self.assertEqual(worker.MAX_HASH_LIMIT, 1 << 62)
        self.assertLess(worker.METAL_NONCE_START + worker.MAX_HASH_LIMIT - 1, 1 << 64)
        gpu = Mock()
        for limit in (0, -1, (1 << 62) + 1):
            with self.assertRaisesRegex(ValueError, 'hash limit'):
                worker.drive(gpu, SimpleNamespace(hash_limit=limit))
        gpu.stdin.write.assert_not_called()
        work = dict(version=1, network='testnet-12', algo=8, prehash='12'*64, timestamp=42, bits=553648127)
        raw, first, final = worker.inputs(work)
        gpu.stdout.read.return_value = struct.pack('<I', 0xffffffff) + worker.digest(first, final, 0)
        args = SimpleNamespace(dir=None, seconds=10, batch=1, hash_limit=1, work_log2=24)
        self.assertEqual(worker.drive(gpu, args)['hashes'], 1)
        gpu.stdin.write.assert_called_once_with(struct.pack('<QII', 0, 1, 24) + raw)
