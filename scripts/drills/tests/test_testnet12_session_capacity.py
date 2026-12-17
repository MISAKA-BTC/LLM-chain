"""Small synthetic inputs for the read-only Mac capacity comparison."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_session_capacity as capacity


class SessionCapacity(unittest.TestCase):
    def setUp(self):
        budget = dict(sourceCommit='c', maximumFreshJobs=2, maximumElapsedSeconds=7200,
                      maximumSetupSeconds=3000, absoluteStopUnixNs=100, publicActivity=False, genesis='g')
        self.start = dict(physicalMemoryBytes=capacity.PHYSICAL, observedUnixNs=3,
                          originalRuntimeDeadlineUnixNs=100, freeBytes=100, carriedBudgets=budget)
        self.rows = [
            dict(observedUnixNs=4+i, clock=dict(genesis='g'), originalRuntimeDeadlineUnixNs=100,
                 freeBytes=free, nativeNodeResidentBytes={str(j+1): size for j in range(8)},
                 nativeNodeAggregateResidentBytes=8*size)
            for i,(size,free) in enumerate([(10,110),(12,90),(7,107)])]

    def test_use_peak_to_trough_and_combined_rss(self):
        result = capacity.sample(self.start, self.rows, 'c')
        self.assertEqual((result['rssBytes'], result['drawdownBytes'], result['eightNodeSamples']), (96,20,3))

    def test_refuse_mixed_and_incomplete_runs(self):
        for key, value in [('observedUnixNs',4), ('clock',dict(genesis='other')),
                           ('nativeNodeAggregateResidentBytes',95), ('originalRuntimeDeadlineUnixNs',101),
                           ('freeBytes',True)]:
            rows=deepcopy(self.rows)
            rows[1][key]=value
            with self.subTest(key=key),self.assertRaises(ValueError):
                capacity.sample(self.start, rows, 'c')
        with self.assertRaises(ValueError):
            capacity.sample(self.start, self.rows, 'other')
        row=dict(self.rows[0],nativeNodeResidentBytes={'1':80})
        with self.assertRaises(ValueError):
            capacity.sample(self.start, [row], 'c')

    def test_pins_are_required(self):
        p=capacity.DATA/'capacity-sources-1216.json'
        self.assertEqual(len(json.loads(capacity.verified(p,capacity.SOURCES))),10)
        with self.assertRaises(ValueError):
            capacity.verified(p,'0'*64)

    def test_high_water_marks_from_different_runs(self):
        samples=[dict(rssBytes=7601209344,drawdownBytes=3441618944),
                 dict(rssBytes=9328541696,drawdownBytes=100)]
        fixture=dict(peakRssBytes=2198814720,peakFootprintBytes=318769624,archiveBytes=343216384)
        def compare(disk,memory):
            return capacity.lower_bounds(samples,fixture,1866691136,disk,memory)
        result=compare(38765780992,26456998543)
        self.assertEqual(result['projectedDiskBytes'],32177635910)
        self.assertEqual(result['requiredDiskBytes'],capacity.DISK_FLOOR)
        self.assertEqual(result['memoryMarginBytes'],-1344161393)
        self.assertTrue(result['belowMinimum'])
        self.assertFalse(compare(32177635910,27801159936)['belowMinimum'])
        self.assertFalse(compare(32177635909,27801159936)['belowMinimum'])
        current=compare(29649481728,27801159936)
        self.assertFalse(current['belowMinimum'])
        self.assertEqual(current['projectedDiskDeficitBytes'],2528154182)
        self.assertFalse(compare(capacity.DISK_FLOOR+1,27801159936)['belowMinimum'])
        self.assertTrue(compare(capacity.DISK_FLOOR,27801159936)['belowMinimum'])
        self.assertTrue(compare(capacity.DISK_FLOOR-1,27801159936)['belowMinimum'])
        self.assertTrue(compare(29649481728,27801159935)['belowMinimum'])
        with self.assertRaises(ValueError):
            compare(32177635910,None)
