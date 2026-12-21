"""Fabricated event rows for parser regression only. No runtime observations."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

import testnet12_tb1_original_timing as t


def h(n):
    return bytes([n]).hex()*64


def events():
    rows = []
    def add(kind, ms, attempt, claim=None, **details):
        rows.append(dict(schema='palw-runtime-events-v1', observer_session_id='s', run_id='r', node_id='n',
                         config_sha256='55'*32, monotonic_domain='clock', source_build_sha256='11'*32,
                         observation_seq=str(len(rows)+1), dropped_before='0', timestamp_basis='occurrence',
                         kind=kind, monotonic_ns=str(ms*10**6), attempt_id=attempt, offer_id=h(1), claim_id=claim,
                         details=details))
    add('telemetry_session_started', 0, None)
    add('job_started', 1, 'a')
    add('job_finished', 11158, 'a', h(2), outcome='ok')
    add('original_sign_started', 11159, 'b')
    add('original_sign_finished', 11160, 'b', h(2), outcome='ok')
    group = dict(txids=list(map(h, range(3, 7))), signed_hashes=list(map(h, range(7, 11))),
                 deadline_exclusive=316, parent=h(11))
    add('original_funded', 11161, 'c', h(2), **deepcopy(group))
    add('four_carrier_template', 11162, 'd', **deepcopy(group))
    add('original_selected', 21945, 'e', h(2), parent=h(11), block=h(12), selected_tip=h(13),
        signed_hashes=group['signed_hashes'], daa=315)
    add('original_window_open', 21947, 'f', h(2), block=h(12), previous=h(13), selected_tip=h(14), candidate_daa=315,
        native_clock_ms=21000, review_end_ms=22000, review_end_daa=316)
    return rows


class Measurement(TestCase):
    def test_boundary_and_real_clock_are_independent(self):
        rows = events()
        result = t.measure(rows, h(2), '11'*32)
        self.assertEqual(result['remainingNativeReviewMs'], 1000)
        self.assertEqual(result['historicalExtraMarginNs'], 0)
        self.assertEqual(result['historicalIntakeMarginNs'], 0)
        self.assertEqual(result['observedOpenAfterReceiptNs'], 2_000_000)
        rows[-2]['monotonic_ns'] = str(21945*10**6+1)
        with TemporaryDirectory() as tmp:
            data = Path(tmp)/'events'
            data.write_text(''.join(json.dumps(row)+'\n' for row in rows))
            result = t.review(data, sha256(data.read_bytes()).hexdigest(), h(2), '11'*32)
            self.assertEqual(result['historicalExtraMarginNs'], -1)
            self.assertFalse(result['generationAcceptance'] or result['publicTimingConfirmed'])
            with self.assertRaises(ValueError):
                t.review(data, '33'*32, h(2), '11'*32)

    def test_no_splicing_or_substituted_signature(self):
        for i, key, value in [(4, 'observer_session_id', 'r'), (6, 'dropped_before', '1'),
                              (7, 'offer_id', h(4)), (4, 'attempt_id', 'z'), (2, 'fixture', True)]:
            rows = events()
            rows[i][key] = value
            with self.assertRaises((ValueError, t.Missing)):
                t.measure(rows, h(2), '11'*32)
        for i, key, value in [(6, 'signed_hashes', [h(5)]*4), (7, 'daa', 316),
                              (8, 'review_end_ms', 21000), (8, 'review_end_daa', 315), (8, 'candidate_daa', 316), (8, 'previous', h(1))]:
            rows = events()
            rows[i]['details'][key] = value
            with self.assertRaises(ValueError):
                t.measure(rows, h(2), '11'*32)
        with self.assertRaises(t.Missing):
            t.measure(events()[:-1], h(2), '11'*32)
