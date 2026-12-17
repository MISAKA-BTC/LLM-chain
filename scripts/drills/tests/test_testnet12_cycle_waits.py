from pathlib import Path
import json
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_cycle_waits import chain_progress, check_clock, interval, log_ns, mac_resources, resource_cut, sample_rows, uploads


def beat(n, seconds, text, h):
    return (f'2026-12-14 01:{seconds//60:02d}:{seconds%60:02d}.000+09:00 [INFO ] '
            f'[palw-heartbeat-miner] heartbeat #{n} {h:0128x} — {text}')


class CycleWaits(unittest.TestCase):
    def setUp(self):
        self.attempts = [dict(slot=i, node='miner-0', pid=42, bootId='boot', network='n',
                              attemptId=str(i), reservation=str(20+i), executionAnchor=f'{10+i:0128x}',
                              startNs=42 + 600_000_000_000*i) for i in range(2)]
        first = log_ns('2026-12-14 01:00:20+09:00')
        self.utc = [first, first+600_000_000_200]
        self.lines = [beat(1, 0, 'granted: first', 10), beat(2, 3, 'holds the open slot, middle', 31),
                      beat(3, 598, 'granted: second', 11)]

    def test_split_by_exact_exec_hash_and_use_monotonic_at_boundary(self):
        r = interval(self.attempts, self.utc, self.lines)
        self.assertEqual(r['utcMinusMonotonicNs'], 200)
        self.assertEqual(r['over600Count'], 0)
        a = r['anchorTiming']
        self.assertEqual((a['logIntervalNs'], a['waitChangeNs']), (598_000_000_000, 2_000_000_200))
        self.assertEqual(a['gaps']['grantToHold']['p99Ns'], 3_000_000_000)
        self.assertEqual(a['gaps']['holdToGrant']['totalNs'], 595_000_000_000)
        self.attempts[1]['startNs'] += 1
        self.assertEqual(interval(self.attempts, self.utc, self.lines)['excessNs'], 1)

    def test_sampled_chain_progress_is_signed_with_unobserved_edges(self):
        rows = [dict(observedUnixNs=t, chain=dict(blue=b, daa=d), clock=dict(timestampMs=c),
                     nativeNodeAggregateResidentBytes=m)
                for t, b, d, c, m in [(1, 10, 5, 100, 4), (3, 14, 7, 110, 6), (7, 12, 6, 100, 3)]]
        r = chain_progress(rows, [0, 10], 10)
        self.assertEqual((r['leadingUtcNs'], r['trailingUtcNs'], r['largestGapNs']), (1, 3, 4))
        self.assertEqual(r['regressions'], dict(blue=1, daa=1, networkClock=1))
        self.assertEqual([p['blueDelta'] for p in r['halves']], [4, -2])
        self.assertEqual(r['overall'], dict(gaps=2, utcSpanNs=6, blueDelta=2, daaDelta=1,
                                           networkClockDeltaMs=0, rssDeltaBytes=-1))
        self.assertEqual(chain_progress(rows[:2], [0, 10], 10)['halves'], [])
        for bad in ([], rows[:1], rows[::-1], rows + rows, [rows[0], dict(rows[1], chain=None)]):
            self.assertFalse(chain_progress(bad, [0, 10], 10)['observed'])
        self.assertFalse(chain_progress(rows, [0, 10], 600_000_000_000)['observed'])

    def test_accelerated_clock_is_not_the_inference_interval(self):
        timing = interval(self.attempts, self.utc, self.lines)
        rows = [dict(observedUnixNs=t, chain=dict(blue=12, daa=7), clock=dict(timestampMs=i*60_000_000),
                     nativeNodeAggregateResidentBytes=5) for i, t in enumerate(self.utc)]
        result = chain_progress(rows, self.utc, timing['intervalNs'])
        self.assertEqual(result['overall']['networkClockDeltaMs'], 60_000_000)
        self.assertEqual((timing['intervalNs'], timing['over600Count']), (600_000_000_000, 0))

    def test_no_substitution_when_an_exec_has_no_unique_log(self):
        for lines in (self.lines[:-1], self.lines + [self.lines[0]]):
            self.assertIsNone(interval(self.attempts, self.utc, lines)['anchorTiming'])

    def test_negative_wait_and_utc_reversal_cannot_change_monotonic_interval(self):
        for utc in (self.utc[::-1], [n-30_000_000_000 for n in self.utc]):
            result = interval(self.attempts, utc, self.lines)
            self.assertIsNone(result['anchorTiming'])
            self.assertEqual(result['intervalNs'], 600_000_000_000)

    def test_reject_gap_different_boot_and_repeat(self):
        with self.assertRaises(ValueError):
            interval(self.attempts, self.utc, self.lines[::2])
        for key in ('bootId', 'slot', 'executionAnchor', 'attemptId', 'startNs'):
            last = self.attempts[1].copy()
            last[key] = 'other' if key == 'bootId' else self.attempts[0][key]
            with self.assertRaises(ValueError):
                interval([self.attempts[0], last], self.utc, self.lines)

    def test_producer_rows_use_wall_windows_without_changing_monotonic_target(self):
        def warning(seconds, message):
            return beat(0, seconds, '', 0).split(' [INFO')[0] + ' [WARN ] [palw-producer] ' + message

        changed = ('holding: producer selected context unavailable: '
                   'producer template/facts no longer match the selected parent and clock')
        missing = 'no block template: local native context unavailable; virtual resolution was not completed: gap'
        lines = [self.lines[0], warning(0, changed), self.lines[1], warning(20, changed),
                 warning(22, 'unrelated ' + changed), self.lines[2], warning(599, missing),
                 warning(620, changed), warning(621, missing)]
        timing = interval(self.attempts, [self.utc[0], self.utc[1] - 200], lines)
        counts = timing['anchorTiming']['producerWarningRows']
        self.assertEqual(counts['betweenStarts'], dict(parentOrDaaChanged=1, localContextUnavailable=1))
        self.assertEqual(counts['fromAnchorToStart'], [
            dict(parentOrDaaChanged=1, localContextUnavailable=0),
            dict(parentOrDaaChanged=0, localContextUnavailable=1)])
        self.assertEqual((timing['intervalNs'], timing['over600Count']), (600_000_000_000, 0))

    def test_bad_warning_clock_does_not_hide_measured_interval(self):
        suffix = (" [WARN ] [palw-producer] holding: producer selected context unavailable: "
                  "producer template/facts no longer match the selected parent and clock")
        self.attempts[1]['startNs'] += 4
        for stamp in ('2026-12-14 01:00:01', 'bad timestamp'):
            result = interval(self.attempts, self.utc, self.lines + [stamp + suffix])
            self.assertEqual(result['anchorTiming']['producerWarningRows'],
                             dict(unavailable='invalid warning timestamp', malformed=1))
            self.assertEqual((result['excessNs'], result['over600Count']), (4, 1))

    def test_parent_observations_exclude_outside_rows_and_keep_repeats(self):
        row = (f'PALW V2 state tip stood at {33:0128x} while the template selected parent is '
               f'{34:0128x}; re-derived the parent state over 1 reverted and 2 applied deltas')
        lines = [row, self.lines[0], row, row, *self.lines[1:], row]
        r = interval(self.attempts, self.utc, lines)['anchorTiming']['parentLogObservations']
        self.assertEqual((r['logRows'], r['distinctTipParentPairs'], r['reverted'], r['applied']), (2, 1, 2, 4))
        self.assertEqual([g['totalNs'] for g in r['gapByRowCount'].values()], [595000000000, 0, 3000000000])

    def test_uploads_bind_claim_pid_genesis_and_count_each_retry_once(self):
        self.attempts[0].update(stage='miss')
        self.attempts[1].update(stage='qualified', claim='claim')
        def log(**changes):
            row = dict(event='paid-archive-tcp-attempt-v1', operation='miner-provider-upload',
                       claim='claim', genesis='g', processId=42, startedUnixMs=1,
                       local='127.0.0.1:42', peer='127.0.0.1:43', initialProviderReceipt=None,
                       completed=True, elapsedMicros=18, tcpStreamReadBytes=20, tcpStreamWrittenBytes=30)
            row.update(changes)
            return json.dumps(row).encode()+b'\n'
        self.assertIsNone(uploads(self.attempts, 'g', None))
        records = uploads(self.attempts, 'g', log()+log()+log(startedUnixMs=2, completed=False))
        self.assertEqual(records[0]['slot'], 1)
        group, = records[0]['transfers']
        self.assertEqual((group['successful']['writtenBytes'], group['failed']['readBytes']), (30, 20))
        for change in [dict(claim='other'), dict(processId=1), dict(genesis='other'), dict(elapsedMicros=17)]:
            with self.assertRaises(ValueError):
                uploads(self.attempts, 'g', log()+log(**change))

    def test_process_generation_and_full_intervals_only(self):
        manifest = [dict(node=i, pid=10+i) for i in range(8)]
        def row(i):
            return dict(session=7, sample=i, unixNs=10*i+1, monotonicNs=10*i, elapsedNs=10,
                        nodes=[dict(**item, startMachTicks=1, rssBytes=i, userDeltaNs=2, systemDeltaNs=1,
                                    diskReadBytes=3*i, diskReadDeltaBytes=3, diskWriteBytes=0, diskWriteDeltaBytes=0)
                               for item in manifest])
        def cut(rows):
            return resource_cut(rows, 'nodes', manifest, {'session': 7}, [12, 41])
        r = cut([row(i) for i in range(1, 6)])
        self.assertEqual((r['sampledNs'], r['meanCpuPercentOfOneCore']), (20, 240))
        self.assertEqual(r['metrics']['rssBytes']['p100'], 32)
        self.assertEqual(r['metrics']['diskReadBytes']['sum'], 48)
        with self.assertRaises(ValueError):
            cut([])
        self.assertIsNone(cut([row(1)])['meanCpuPercentOfOneCore'])
        self.assertFalse(cut([row(1)])['observed'])
        for field in ['pid', 'startMachTicks', 'diskReadBytes', 'diskWriteDeltaBytes']:
            rows = [row(1), row(2), row(3)]
            rows[-1]['nodes'][0][field] += 1
            with self.assertRaises(ValueError):
                cut(rows)
        with self.assertRaises(ValueError):
            cut([row(1), row(3)])

    def test_clock_drift_invalidates_only_the_diagnostic_join(self):
        check_clock(600_015_000_000, 600_000_000_000)
        with self.assertRaises(ValueError):
            check_clock(601_000_000_000, 600_000_000_000)

    def test_native_mac_stream_binds_manifest_and_preserves_sparse_host_observations(self):
        manifest = [dict(node=i, pid=10+i) for i in range(8)]
        session = dict(originUnixNs=1, absoluteStopUnixNs=60, genesis='g', sourceCommit='s')
        binding = dict(binarySha256='b', manifestSha256='m')
        rows = [dict(**binding, sample=i, unixNs=10*i, monotonicNs=10*i, elapsedNs=10,
                     nodes=[dict(**n, startMachTicks=1, rssBytes=1, userDeltaNs=2, systemDeltaNs=0,
                                 diskReadBytes=0, diskReadDeltaBytes=0, diskWriteBytes=0, diskWriteDeltaBytes=0)
                            for n in manifest]) for i in range(1, 5)]

        def cut():
            return mac_resources(iter(rows), manifest, binding, [10, 41], session, 48)

        self.assertNotIn('host', cut())
        for i in (0, 2):
            rows[i]['host'] = dict(scope='whole host', unixNs=10*i+11, elapsedNs=1, gpuDevicePercent=70,
                                   lo0RxBytes=i*5, lo0TxBytes=i*7)
        report = cut()
        self.assertEqual(report['nodes']['sampledNs'], 30)
        self.assertEqual(report['host']['loopback'], dict(spanNs=20, rxBytes=10, txBytes=14))
        for key, value in [('manifestSha256', 'other'), ('binarySha256', 'other'), ('genesis', 'other'),
                           ('unixNs', 49), ('host', dict(rows[0]['host'], unixNs=49)),
                           ('host', dict(rows[0]['host'], unixNs=21, elapsedNs=2))]:
            before = rows[1]
            rows[1] = dict(before, **{key: value})
            with self.assertRaises(ValueError):
                cut()
            rows[1] = before

    def test_host_gaps_do_not_invent_zero_or_add_loopback_directions(self):
        def row(i, **details):
            return dict(genesis='g', scope='whole host', index=i, unixNs=100+i*10, elapsedNs=1, **details)
        def cut(rows):
            return resource_cut(rows, 'host', [dict(node=i, pid=i+10) for i in range(8)], {'genesis': 'g'}, [99, 120])
        rows = [row(0, gpuDevicePercent=0, lo0RxBytes=7, lo0TxBytes=5), row(1, missing='Timeout'),
                row(2, gpuDevicePercent=80, lo0RxBytes=18, lo0TxBytes=15)]
        r = cut(rows)
        self.assertEqual((r['missing'], r['metrics']['gpuDevicePercent']['count']), (1, 2))
        self.assertEqual(r['loopback'], dict(spanNs=20, rxBytes=11, txBytes=10))
        self.assertEqual(r['maxGapNs'], 20)
        self.assertIsNone(cut(rows[:2])['loopback'])
        self.assertFalse(cut([row(0, missing='Timeout')])['observed'])
        with self.assertRaises(ValueError):
            cut([])
        for key, change in [('genesis', 'other'), ('lo0RxBytes', 1), ('gpuDevicePercent', 101)]:
            with self.assertRaises(ValueError):
                cut(rows[:2]+[dict(rows[2], **{key: change})])

    def test_sample_file_binds_raw_compressed_bytes_and_requires_complete_records(self):
        import gzip
        import hashlib
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)/'samples'
            for raw in (b'{"node":2}\n', gzip.compress(b'{"node":2}\n')):
                path.write_bytes(raw)
                self.assertEqual(list(sample_rows((path, hashlib.sha256(raw).hexdigest()))), [dict(node=2)])
                with self.assertRaises(ValueError):
                    list(sample_rows((path, '1'*64)))
            path.write_bytes(b'{}')
            with self.assertRaises(ValueError):
                list(sample_rows((path, hashlib.sha256(b'{}').hexdigest())))
