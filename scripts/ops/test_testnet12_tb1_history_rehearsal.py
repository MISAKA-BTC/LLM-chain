"""Synthetic diagnostic inputs only. No recorded history or node is required."""
from hashlib import sha256
import json
import unittest
from unittest.mock import patch

import testnet12_tb1_history_rehearsal as history
from test_testnet12_tb1_first_window import capture


def sample():
    data = capture(jump=148)
    rows = data['trace']
    # Exactly one origin for the shared ROLE screen. DAA stays put at the
    # Blue jump. Keep an occupied non-heartbeat child in the replay too.
    rows[190][6] = 6
    for i in range(len(rows), 342):
        rows.append([f'{i+2:0128x}', 1001+i, 2000+(i+1)//2, 1_000_000+i*60_000,
                     rows[-1][0], 1, 8])
    tip = rows[-1]
    for _, point, parents in data['anchors'][1]:
        point.update(block=tip[0], blue=tip[1], daa=tip[2], parent=tip[4])
        parents[:] = [tip[0]]
    return data


def encode(data):
    raw = json.dumps(data).encode()
    return raw, sha256(raw).hexdigest()


class HistoryRehearsal(unittest.TestCase):
    def test_same_origin_no_interpolation_or_authority(self):
        data = sample()
        raw, pin = encode(data)
        saved = history.fixture(data['trace'], pin)
        with patch.object(history, 'verify_child', wraps=history.verify_child) as check:
            report = history.replay(raw, pin, supplied=json.loads(json.dumps(saved)))
        self.assertEqual(check.call_count, 340)
        self.assertEqual(report['projectedHeartbeat']['otherAlgoEdges'], 1)
        self.assertEqual(report['selectedEdges'], 341)
        self.assertEqual(report['unchangedDaaEdges'], 170)
        self.assertEqual(report['elapsedMs'], 341*60_000)
        self.assertEqual(report['blueJumpEdges'], 1)
        self.assertEqual(report['skippedBlueScores'], 1)
        self.assertEqual(report['fixedBlueExecPanel'], dict(origins=1, missingCutOrigins=1))
        self.assertEqual(report['hypotheticalCarrierScreen']['outcomes']['ignoreHeaderOccupancy'],
                         {'carrierRoomOnly': 1})
        self.assertTrue(report['diagnosticOnly'])
        for key in ('launchAuthorized', 'signingAuthorized', 'activationAllowed', 'reservationVerified'):
            self.assertIs(report[key], False)

    def test_no_reordering_retiming_or_changed_identity(self):
        raw, pin = encode(sample())
        rows = history.load_capture(raw, pin)['trace']
        for key, value in (('parent', rows[0][0]), ('block', '1'*128), ('elapsedMs', 59999),
                           ('daaDelta', False), ('blueDelta', 1), ('transactions', 2), ('algo', 6)):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, 'fixture differs'):
                saved = history.fixture(rows, pin)
                saved['steps'][147][key] = value
                history.replay(raw, pin, supplied=saved)
        saved = history.fixture(rows, pin)
        saved['steps'][5:7] = reversed(saved['steps'][5:7])
        with self.assertRaisesRegex(ValueError, 'fixture differs'):
            history.replay(raw, pin, supplied=saved)
        with self.assertRaisesRegex(ValueError, 'changed selected capture'):
            history.replay(raw+b' ', pin)

    def test_capture_must_be_contiguous_and_pinned_at_both_ends(self):
        for field, value in ((0, '0'*128), (1, 1000), (2, 2080), (3, 10), (4, '1'*128)):
            data = sample()
            data['trace'][100][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                history.replay(*encode(data))
        data = sample()
        data['anchors'][1][1][0]['peer'] = 'different'
        with self.assertRaises(ValueError):
            history.replay(*encode(data))

    def test_truncated_comparison_and_duplicate_keys_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'screen bounds'):
            history.replay(*encode(capture()))
        raw = b'{"trace":[],"trace":[]}'
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            history.replay(raw, sha256(raw).hexdigest())


if __name__ == '__main__':
    unittest.main()
