import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / 'check_pruned_retention_cycles.py'


class RetentionBoundaryTests(unittest.TestCase):
    def check_cycles(self, points, expected):
        with tempfile.TemporaryDirectory() as directory:
            logs = []
            for peer_id in (1, 2):
                path = Path(directory) / f'peer-{peer_id}.log'
                lines = [f"PALW storage runtime: peer={peer_id:036x} genesis={'a' * 128} params={'b' * 64} "
                         "archival=false storage_cap_bytes=Some(4096)"]
                for daa, expiry in points:
                    drained = 'true' if expiry is None or expiry >= daa else 'false'
                    deadline = 'None' if expiry is None else f'Some({expiry})'
                    lines.append(f'PALW prefix GC: point={daa:0128x} checkpoint={daa:0128x} checkpoint_daa={daa} '
                                 f'rows=1 drained={drained} next_expiry={deadline}')
                path.write_text('\n'.join(lines) + '\n')
                logs.append(str(path))
            result = subprocess.run([sys.executable, str(SCRIPT), *logs, '--from-daa', '100', '--retention-daa', '10',
                                     '--periods', '2'], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0 if expected else 1, result.stderr)
            report = json.loads(result.stdout)
            self.assertIs(report['prefixHistoryDrained'], expected)
            return report['peers'][0]['periods']

    def test_final_boundary_backlog_cannot_pass_on_earlier_or_later_drain(self):
        periods = self.check_cycles([(100, None), (110, None), (120, 119), (125, None)], False)
        self.assertEqual(periods[1]['boundaryNextExpiry'], 119)

    def test_first_boundary_backlog_cannot_pass_on_later_drain(self):
        self.check_cycles([(100, None), (110, 109), (115, None), (120, None)], False)

    def test_multiple_batches_at_boundary_and_newer_deadlines(self):
        periods = self.check_cycles([(100, None), (110, 109), (110, None), (123, 120)], True)
        self.assertEqual(periods[1]['boundaryCheckpointDaa'], 123)
        self.assertEqual(periods[1]['boundaryNextExpiry'], 120)


if __name__ == '__main__':
    unittest.main()
