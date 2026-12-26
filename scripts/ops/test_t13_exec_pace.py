import unittest

from t13_exec_pace import SECOND, analyze


def capture(n=3, burst=False, algo=10):
    ports = [1, 2]
    rows = [dict(event='start', us=10, wallMs=0, duration=n, ports=ports),
            dict(event='end', us=10 + n * SECOND, wallMs=n * 1000)]
    for p in ports:
        peer = dict(network='devnet-1', sink='a' * 128, port=p)
        rows.append(dict(event='ready', us=1, subscription=p, **peer))
        for t in [2, *range(3 * SECOND, n * SECOND, 3 * SECOND), 11 + n * SECOND]:
            rows.append(dict(event='state', us=t, accepted=0, refused=0, since=1, permits=0,
                             next=0, executions=0, daa=8, open=True, **peer))
        for i in range(n):
            rows.append(dict(event='block', us=50 + p + i * (10 if burst else SECOND),
                             algo=algo, daa=8, hash=f'{i:0128x}', timestamp=i * 1000, port=p,
                             txids=['b' * 128] if i < 7 else []))
    return sorted(rows, key=lambda r: r['us'])


class Pace(unittest.TestCase):
    def test_callbacks_are_per_peer_and_per_hash(self):
        rows = capture()
        rows.insert(5, rows[5].copy())
        result = analyze(rows)
        self.assertTrue(result['one_round_per_second_observed'])
        self.assertEqual(result['unique_blocks'], 3)
        self.assertEqual(result['ports'][1]['repeats'], 1)
        self.assertEqual(result['max_arrival_spread_us'], 1)
        self.assertEqual(result['ports'][1]['deltas']['accepted'], 0)

    def test_signed_timestamps_cannot_hide_burst(self):
        result = analyze(capture(120, burst=True))
        self.assertFalse(result['one_round_per_second_observed'])
        self.assertEqual(result['common_rounds']['bps'], 1)
        self.assertEqual(result['common_rounds']['empty'], 119)
        self.assertEqual(result['ports'][1]['round_txids'], dict(occurrences=7, distinct=1))

    def test_heartbeat_and_silence(self):
        rows = capture(algo=8)
        for trace in [rows, [r for r in rows if r['event'] != 'block']]:
            result = analyze(trace)
            self.assertFalse(result['one_round_per_second_observed'])
            self.assertEqual(result['common_rounds']['longest_gap_us'], 3 * SECOND)

    def test_missing_peer_or_disagreement(self):
        rows = capture()
        rows[5]['hash'] = 'd' * 128
        self.assertFalse(analyze(rows)['one_round_per_second_observed'])
        rows[-1]['sink'] = 'e' * 128
        self.assertFalse(analyze(rows)['equal_end_sinks'])

    def test_exclude_deadline(self):
        rows = capture()
        rows.insert(-3, dict(rows[5], hash='e' * 128, us=10 + 3 * SECOND))
        self.assertEqual(analyze(rows)['unique_blocks'], 3)

    def test_bad_capture(self):
        for i, patch in [(0, dict(network='mainnet')), (2, dict(sink='f' * 128)),
                         (0, dict(subscription=None)), (-1, dict(since=5)), (6, dict(daa=9)),
                         (4, dict(duration=4)), (-1, dict(event='fault')), (6, dict(us=0))]:
            rows = capture()
            rows[i].update(patch)
            with self.subTest(i=i, patch=patch), self.assertRaises(ValueError):
                analyze(rows)
        with self.assertRaises(ValueError):
            analyze(capture()[:-1])
        with self.assertRaises(ValueError):
            analyze([r for r in capture() if r['event'] != 'state'])


if __name__ == '__main__':
    unittest.main()
