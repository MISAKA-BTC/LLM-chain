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
                self.assertEqual(exchanges, [(0, counts[0]), (counts[0], counts[1])])
