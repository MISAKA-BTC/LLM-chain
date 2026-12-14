import ctypes
import os
import plistlib
from pathlib import Path
import tempfile
import unittest

from palw_macos_node_samples import Stopped, Timebase, Usage, check_manifest, closed, host_counters, interval


class NodeSamplesTests(unittest.TestCase):
    def test_sdk_layout_and_timebase(self):
        self.assertEqual(ctypes.sizeof(Usage), 160)
        self.assertEqual(Usage.diskio_bytesread.offset, 144)
        self.assertEqual(Timebase(125, 3).ns(24_000_000), 1_000_000_000)
        self.assertEqual(Timebase(1, 1).ns(2**55 + 1), 2**55 + 1)

    def test_host_metrics_are_whole_device_not_per_process(self):
        gpu = plistlib.dumps([{'PerformanceStatistics': {'Device Utilization %': 0}}])
        net = ('lo0 16384 <Link#1> 1 0 9007199254740993 2 0 397 0\n'
               'lo0 16384 127 127.0.0.1 1 - 40 2 - 50 -\n')
        self.assertEqual(host_counters(gpu, net),
                         dict(gpuDevicePercent=0, lo0RxBytes=9007199254740993, lo0TxBytes=397))
        for bad in ('', net + net, net.replace('397', '-')):
            with self.assertRaises(ValueError):
                host_counters(gpu, bad)
        with self.assertRaises(ValueError):
            host_counters(plistlib.dumps([]), net)

    def test_interval(self):
        start = Usage(proc_start_abstime=7, user_time=3, diskio_bytesread=5, diskio_byteswritten=20)
        end = Usage(proc_start_abstime=7, user_time=24_000_003, system_time=12_000_000,
                    resident_size=17, diskio_bytesread=7, diskio_byteswritten=20)
        args = ({'node': 0, 'pid': 42}, start, end, Timebase(125, 3), 1_000_000_000)
        row = interval(*args)
        self.assertEqual(row['cpuPercent'], 150)
        self.assertEqual(row['rssBytes'], 17)
        self.assertEqual(row['diskReadBytes'], 7)
        self.assertEqual(row['diskReadDeltaBytes'], 2)
        self.assertEqual(row['diskWriteDeltaBytes'], 0)
        end.proc_start_abstime = 8
        with self.assertRaises(Stopped):
            interval(*args)
        end.proc_start_abstime = 7
        end.diskio_bytesread = 4
        with self.assertRaises(Stopped):
            interval(*args)

    def test_pinned_manifest(self):
        rows = [dict(node=i, pid=i+1, executable='/bin/node', binarySha256='a'*64) for i in range(8)]
        check_manifest(rows, 'a'*64)
        with self.assertRaises(ValueError):
            check_manifest(rows, 'b'*64)
        rows[3]['pid'] = 1
        with self.assertRaises(ValueError):
            check_manifest(rows, 'a'*64)

    def test_older_closure_does_not_stop_current_generation(self):
        with tempfile.TemporaryDirectory() as directory:
            runtime = Path(directory)
            old = runtime / 'native-close-1.json'
            old.touch()
            os.utime(old, (1, 1))
            self.assertFalse(closed(runtime, 2_000_000_000))
            (runtime / 'stopped-3.json').touch()
            self.assertTrue(closed(runtime, 2_000_000_000))


if __name__ == '__main__':
    unittest.main()
