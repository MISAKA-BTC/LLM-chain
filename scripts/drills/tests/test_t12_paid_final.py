import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import t12_paid_final as t12


def h(i):
    return f"{i:0128x}"


VECTORS = json.loads((Path(__file__).resolve().parents[3] /
    "docs/evidence/palw/pgm1-common-runtime/hex64-ticket-vectors.json").read_text())["vectors"]


def winner_report(v):
    return dict(descriptor=v["decoder"], counts=v["counts"], roots=v["roots"], ticket=v["ticket"],
                target="00" + "80" + "00" * 31, difficultySnapshot=h(17), closeDaa=100)


class FinalCollectionTest(unittest.TestCase):
    def collect(self, root, *, reorg=False, winner=True, approval=True, wrong_profile=False, wrong_child=False, excluded=None, wrong_cut=False):
        state = dict(parent=h(2), root=h(3), bytes=12, sha256="ab" * 32)
        checkpoint = dict(genesis=t12.GENESIS, parent=h(2), parentStateRoot=h(3), palwCommitment=h(4), params="ab"*32, schedule="cd"*32)
        fleet = dict(checkpoint=checkpoint, nodes=[dict(peer=i, importEpoch=1) for i in range(4)])
        attempt = VECTORS[1]["attempt"]
        report = dict(claim=h(6), finalMarker=h(7), finalBlock=h(2), originalBlock=h(8), close=h(9),
                      approvalBlock=h(10), attempt=attempt, court="ReplayVerified", point=h(2), actor=h(13), committedRoot=h(4),
                      committingChild=h(1), genesis=t12.GENESIS, params=checkpoint["params"], schedule=checkpoint["schedule"])
        verified = dict(report, winner=winner_report(VECTORS[1]) if winner else None,
                        g14Approval=dict(block=h(10), actor=h(13), producerActor=h(14), executorActor=h(15)) if approval else {})
        if wrong_cut:
            verified["winner"]["closeDaa"] += 1
        if excluded:
            verified["g14Approval"][excluded] = report["actor"]
        if wrong_profile:
            verified["schedule"] = "ef"*32
        if wrong_child:
            report["committingChild"] = h(12)
        after = dict(fleet, checkpoint=dict(checkpoint, parent=h(11))) if reorg else fleet
        node = Mock()
        node.call.return_value = dict(network="testnet-12")
        with (patch.object(t12, "observe", side_effect=[fleet, after]),
              patch.object(t12, "pinned_carriage", return_value=state) as carriage,
              patch.object(t12, "block_read", return_value=dict(verboseData=dict(isChainBlock=True), header=dict(daaScore=100))),
              patch.object(t12.subprocess, "check_output",
                           side_effect=[json.dumps(report), json.dumps(verified)])):
            result = t12.collect([node] * 4, h(1), h(6), h(7), attempt, Path(__file__), root)
            self.assertEqual(carriage.call_count, 4)
            return result

    def test_requires_native_winner_and_stable_four_node_result(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for reason, kwargs in (("checkpoint moved", dict(reorg=True)), ("winner-only", dict(winner=False)),
                                   ("approval body missing", dict(approval=False)), ("consensus profile", dict(wrong_profile=True)),
                                   ("different checkpoint", dict(wrong_child=True)), ("different EXEC close DAA", dict(wrong_cut=True)),
                                   ("independent selected seat", dict(excluded="producerActor")),
                                   ("independent selected seat", dict(excluded="executorActor"))):
                output = root / (reason + str(kwargs.get("excluded", "")))
                with self.assertRaisesRegex(ValueError, reason):
                    self.collect(output, **kwargs)
                self.assertFalse((output / "report.json").exists())
            report = self.collect(root / "ok")
            self.assertEqual(len(report["fleet"]["nodes"]), 4)
            self.assertEqual(json.loads((root / "ok/report.json").read_text()), report)

    def test_ticket_vectors_and_strict_target(self):
        for vector in VECTORS:
            winner = winner_report(vector)
            value = int(winner["ticket"], 16)
            t12.verify_winner(dict(winner, target=f"{value+1:066x}"), vector["attempt"])
            with self.assertRaisesRegex(ValueError, "misses"):
                t12.verify_winner(dict(winner, target=f"{value:066x}"), vector["attempt"])
            with self.assertRaisesRegex(ValueError, "four roots"):
                t12.verify_winner(dict(winner, roots=list(reversed(winner["roots"]))), vector["attempt"])
