"""Local observations are positive evidence only. No authorization or network."""
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from devnet_tb1_timeline import timeline
from test_devnet_tb1_handover import h, view


class Timeline(unittest.TestCase):
    def test_rollback_and_local_ack_are_distinct(self):
        prefix = f"discard-this [palw-tb1-holder] KEY assignment={h(10)} seat=3 state="
        events = [prefix + "OwnerUnsigned", prefix + "SigningStarted",
                  prefix + f"SignedOriginal tip={h(140)} restored=true",
                  prefix + f"LocalSubmissionAccepted tx={h(90)} tip={h(140)} relay=true offline=true",
                  prefix.replace(h(10), h(11)) + "SigningStarted"]
        report = timeline([view(3,40), view(4,42), view(3,41)], events)
        last = report["seats"][3]
        self.assertEqual(last["departedAt"], [h(141)])
        self.assertEqual(len(last["local"]), 4)
        self.assertTrue(last["submissionObserved"] and last["originalObserved"])
        self.assertFalse(last["selectedNow"] or report["signingAuthorized"] or report["resendAuthorized"])
        self.assertTrue(last["local"][-1]["offline"])
        self.assertNotIn("discard-this", json.dumps(report))

    def test_no_signing_inference_or_cross_election(self):
        row = view(1,40)
        seat = timeline([row])["seats"][2]
        self.assertFalse(seat["selectedNow"] or seat["local"])
        other = view(2,41)
        other["currentGeneration"]["successor"]["resultBlock"] = h(111)
        with self.assertRaises(ValueError):
            timeline([row, other])
        with self.assertRaises(ValueError):
            timeline([row], [f"[palw-tb1-holder] KEY assignment={h(10)} seat=0 state=SignedOriginal"])
        with self.assertRaises(ValueError):
            timeline([])
        other = view(1,41)
        other["selectedTip"] = row["selectedTip"]
        with self.assertRaises(ValueError):
            timeline([row, other])
