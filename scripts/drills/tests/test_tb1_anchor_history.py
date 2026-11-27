import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tb1_exec_window import anchor_history


class AnchorHistoryTests(unittest.TestCase):
    def read(self, client, key):
        height = int(key) if key.isdecimal() else 8
        return dict(header=dict(blueScore=height, daaScore=height, powAlgoId=6 if height == 5040 else 8),
                    verboseData=dict(selectedParentHash=str(height - 1), mergeSetBluesHashes=[], mergeSetRedsHashes=[]))

    def test_mature_path_reaches_original_acceptance(self):
        with patch('tb1_exec_window.block_read', self.read):
            history = anchor_history(None, '5040', dict(acceptedBlock='8', phaseDeadlineDaa=5039))
        self.assertEqual(history['selectedSuccessors'], 5032)
        self.assertEqual(history['distinctBlocks'], 5032)
        self.assertEqual(history['algorithmsAtOrAfterSlot'], {6: 1, 8: 1})
        self.assertEqual(history['attemptsAtOrAfterSlot'][0]['block'], '5040')

    def test_different_acceptance_at_same_score_is_rejected(self):
        with patch('tb1_exec_window.block_read', self.read):
            with self.assertRaisesRegex(ValueError, 'selected-parent path'):
                anchor_history(None, '450', dict(acceptedBlock='other', phaseDeadlineDaa=14))
