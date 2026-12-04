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
    def collect(self, root, *, reorg=False, winner=True, approval=True, wrong_profile=False, wrong_child=False, excluded=None, wrong_cut=False, swapped_publications=False, post_final=False, bad_notice=False):
        state = dict(parent=h(2), root=h(3), bytes=12, sha256="ab" * 32)
        checkpoint = dict(genesis=t12.GENESIS, parent=h(2), parentStateRoot=h(3), palwCommitment=h(4), params="ab"*32, schedule="cd"*32)
        fleet = dict(checkpoint=checkpoint, nodes=[dict(peer=i, importEpoch=1) for i in range(4)])
        attempt = VECTORS[1]["attempt"]
        report = dict(claim=h(6), finalMarker=h(7), finalBlock=h(2), originalBlock=h(8), close=h(9),
                      approvalBlock=h(10), attempt=attempt, court="ReplayVerified", point=h(2), actor=h(13), committedRoot=h(4),
                      committingChild=h(1), genesis=t12.GENESIS, params=checkpoint["params"], schedule=checkpoint["schedule"])
        verified = dict(report, tb1=dict(execCertificate=h(16), panelClose=h(17), panelCertificate=h(18)), winner=winner_report(VECTORS[1]) if winner else None,
                        g14Approval=dict(block=h(10), actor=h(13), producerActor=h(14), executorActor=h(15)) if approval else {})
        if post_final:
            report.update(court="PostFinalNotice", finalDaa=100)
            verified.update(report, postFinal=dict(noticeUntilDaa=3883 + int(bad_notice), noticeWidthDaa=3783,
                            minerLiabilitySompi=1778248056000, panelLiabilitySompi=1778248056000))
        if swapped_publications:
            verified["tb1"]["execCertificate"], verified["tb1"]["panelCertificate"] = h(18), h(16)
        order = [h(i) for i in (9, 16, 8, 17, 18, 10, 2, 1)]
        def read_block(peer, block, transactions):
            return dict(verboseData=dict(isChainBlock=True), header=dict(daaScore=100, blueScore=order.index(block)))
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
              patch.object(t12, "block_read", side_effect=read_block),
              patch.object(t12.subprocess, "check_output",
                           side_effect=[json.dumps(report), json.dumps(verified)]) as reader):
            result = t12.collect([node] * 4, h(1), h(6), h(7), attempt, Path(__file__), root, root.parent / "profile.json")
            self.assertTrue(all(call.args[0][2] == str((root.parent / "profile.json").resolve()) for call in reader.call_args_list))
            self.assertEqual(carriage.call_count, 4)
            return result

    def test_requires_native_winner_and_stable_four_node_result(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "profile.json").write_text("{}")
            for reason, kwargs in (("checkpoint moved", dict(reorg=True)), ("winner-only", dict(winner=False)),
                                   ("out of selected-chain order", dict(swapped_publications=True)), ("approval body missing", dict(approval=False)), ("consensus profile", dict(wrong_profile=True)),
                                   ("different checkpoint", dict(wrong_child=True)), ("different EXEC close DAA", dict(wrong_cut=True)),
                                   ("independent selected seat", dict(excluded="producerActor")),
                                   ("independent selected seat", dict(excluded="executorActor"))):
                output = root / (reason + str(kwargs.get("excluded", "")))
                with self.assertRaisesRegex(ValueError, reason):
                    self.collect(output, **kwargs)
                self.assertFalse((output / "report.json").exists())
            with self.assertRaisesRegex(ValueError, "post-Final notice"):
                self.collect(root / "bad-notice", post_final=True, bad_notice=True)
            post = self.collect(root / "post", post_final=True)
            self.assertEqual(post["final"]["postFinal"]["noticeUntilDaa"], 3883)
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
