from copy import deepcopy
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_outage_final as drill


class Outage(unittest.TestCase):
    def test_custody_and_process_reappearance(self):
        with tempfile.TemporaryDirectory() as d, patch.object(drill.subprocess, "check_output", return_value="node") as ps:
            root = Path(d)
            for i in range(1, 5):
                directory = root / f"node-{i}" / "keys"
                directory.mkdir(parents=True)
            self.assertEqual(len(drill.isolation(root)), 4)
            key = directory / "mad2-ballot.seed"
            key.symlink_to(directory / "absent")
            with self.assertRaisesRegex(ValueError, "mounted"):
                drill.isolation(root)
            key.unlink()
            ps.return_value = "fixture --t12-vote-hex64"
            with self.assertRaisesRegex(ValueError, "process"):
                drill.isolation(root)

    def test_reject_different_fleet_authority_or_reorg(self):
        node = dict(peer=1, importEpoch=0, genesis="g", params="p", schedule="s")
        fleet = dict(nodes=[node], checkpoint=dict(block=1))
        model = dict(effectiveAdmissionBlock=3, effectiveAdmissionMarker=4, effectiveAdmissionOpening=5, latestProposal=None)
        start = dict(fleet=fleet, status="authorized", admission=dict(model=model),
                     committee=dict(authority=1, authorityEnrolled=True, commonAdmissionActive=True))
        drill.check_continuity(start, start, fleet, fleet)
        for section, keyword in (("committee", "authority"), ("admission", "model"), ("fleet", "nodes")):
            end = deepcopy(start)
            end[section][keyword] = {"authority": 2, "model": dict(model, effectiveAdmissionBlock=4),
                                     "nodes": [dict(node, importEpoch=1)]}[keyword]
            with self.assertRaises(ValueError):
                drill.check_continuity(start, end, fleet, fleet)
        with self.assertRaisesRegex(ValueError, "detached"):
            drill.check_continuity(start, start, fleet, dict(fleet, checkpoint=dict(block=8)))
