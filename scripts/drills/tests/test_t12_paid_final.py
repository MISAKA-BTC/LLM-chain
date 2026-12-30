from hashlib import sha256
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
                target="00" + "80" + "00" * 31, difficultySnapshot=h(17), closeDaa=100, originalDaa=101)


class FinalCollectionTest(unittest.TestCase):
    def collect(self, root, *, reorg=False, winner=True, approval=True, wrong_profile=False, wrong_child=False,
                excluded=None, wrong_cut=False, swapped_publications=False, post_final=False, bad_notice=False, change=None, outage=None, tips=None, evidence=None):
        state = dict(parent=h(2), root=h(3), bytes=12, sha256="ab" * 32)
        checkpoint = dict(genesis=t12.GENESIS, parent=h(2), parentStateRoot=h(3), parentDaa=103, palwCommitment=h(4), params="ab"*32, schedule="cd"*32)
        fleet = dict(checkpoint=checkpoint, nodes=[dict(peer=i, importEpoch=1, sink=h(30), selectedDaa=103, virtualDaa=103) for i in range(4)])
        attempt = VECTORS[1]["attempt"]
        report = dict(profileSha256=sha256(b"{}").hexdigest(), claim=h(6), finalMarker=h(7), finalBlock=h(2), originalBlock=h(8), close=h(9),
                      duty=h(19), daa=103, finalDaa=103, deadline=103, approvalBlock=h(10), attempt=attempt,
                      court="ReplayVerified", point=h(2), actor=h(13), committedRoot=h(4),
                      committingChild=h(1), genesis=t12.GENESIS, params=checkpoint["params"], schedule=checkpoint["schedule"])
        verified = dict(report, tb1=dict(execCertificate=h(16), panelClose=h(17), panelCertificate=h(18)), winner=winner_report(VECTORS[1]) if winner else None,
                        g14Approval=dict(block=h(10), duty=h(19), daa=102, actor=h(13), producerActor=h(14), executorActor=h(15)) if approval else {})
        if post_final:
            report.update(court="PostFinalNotice", deadline=104)
            verified.update(report, postFinal=dict(noticeUntilDaa=3886 + int(bad_notice), noticeWidthDaa=3783,
                            minerLiabilitySompi=1778248056000, panelLiabilitySompi=1778248056000))
        if swapped_publications:
            verified["tb1"]["execCertificate"], verified["tb1"]["panelCertificate"] = h(18), h(16)
        order = [h(i) for i in (9, 16, 8, 17, 18, 10, 2, 1)]
        scores = dict(zip(order, (100, 100, 101, 101, 102, 102, 103, 103)))
        if outage:
            checkpoint["genesis"] = report["genesis"] = verified["genesis"] = h(24)
            report.pop("profileSha256")
            verified.pop("profileSha256")
            verified["winner"]["model"] = h(25)
            verified["restart"] = dict(certificate=h(21), start=h(22), ready=h(23), startDaa=95,
                                       certifiedDaa=90, **{"from": 95, "until": 98})
            order[:0] = [h(21), h(22), h(23)]
            scores.update({h(21): 90, h(22): 95, h(23): 96})
        if change:
            change(checkpoint, report, verified, scores)

        def read_block(peer, block, transactions):
            return dict(verboseData=dict(isChainBlock=True), header=dict(daaScore=scores[block], blueScore=order.index(block)))
        if wrong_cut:
            verified["winner"]["closeDaa"] += 1
        if excluded:
            verified["g14Approval"][excluded] = report["actor"]
        if wrong_profile:
            verified["schedule"] = "ef"*32
        if wrong_child:
            report["committingChild"] = h(12)
        after = dict(fleet, checkpoint=dict(checkpoint, parent=h(11))) if reorg else fleet
        reads = [fleet, after]
        if tips:
            reads = [dict(fleet, nodes=[dict(node,sink=h(tip)) for node,tip in zip(fleet["nodes"],row,strict=True)])
                     for row in tips]
        node = Mock()
        node.call.return_value = dict(network="devnet-1" if outage else "testnet-12")
        with (patch.object(t12, "observe", side_effect=reads) as observe,
              patch.object(t12, "pinned_carriage", return_value=state) as carriage,
              patch.object(t12, "block_read", side_effect=read_block),
              patch.object(t12.subprocess, "check_output",
                           side_effect=[json.dumps(report), json.dumps(verified)]) as reader):
            if outage and outage.get("ordinary"):
                target = dict(child=h(1), claim=h(6), marker=h(7), attempt=attempt,
                              identities=[dict(peer=i, importEpoch=1) for i in range(4)])
                with patch("t12_final_discovery.discover", return_value=target):
                    return t12.collect_discovered([node]*4, evidence, Path(__file__), root,
                                                  until=t12.time.monotonic()+60, isolated=outage)
            if outage:
                result = t12._collect([node] * 4, h(1), h(6), h(7), attempt, Path(__file__), root, None, outage)
                self.assertTrue(all(c.args[0][7:13] == outage["args"] for c in reader.call_args_list))
                self.assertFalse((root / "report.json").exists())
                return result
            result = t12.collect([node] * 4, h(1), h(6), h(7), attempt, Path(__file__), root, root.parent / "profile.json",
                                 worker_evidence=evidence)
            self.assertTrue(all(call.args[0][2] == str((root.parent / "profile.json").resolve()) for call in reader.call_args_list))
            self.assertEqual(carriage.call_count, 4)
            self.assertEqual([call.kwargs for call in observe.call_args_list],
                             [dict(include_parent_daa=True, include_selected_daa=True)] * len(reads))
            return result

    def test_ordinary_isolated_profile_has_no_outage_credit(self):
        spec = dict(genesis=h(24), params="ab"*32, schedule="cd"*32, args=["wire","digest","profile"], ordinary=True)
        with tempfile.TemporaryDirectory() as d, patch("t12_paid_replay.check_isolated", return_value={"matchingPositions":98}):
            root = Path(d)
            result = self.collect(root/"ordinary", outage=spec, evidence={},
                                  change=lambda c,r,v,s: v.pop("restart"))
            self.assertEqual(result["workerReplay"]["matchingPositions"], 98)
            self.assertEqual(result["scope"], "isolated paid Final only")
            self.assertEqual(result, json.loads((root/"ordinary/report.json").read_bytes()))
            with self.assertRaisesRegex(ValueError, "different isolated launch"):
                self.collect(root/"other", outage=dict(spec, params="de"*32), evidence={})
            with self.assertRaisesRegex(ValueError, "different selected tips"):
                self.collect(root/"split", outage=spec, evidence={}, tips=[[30]*4, [30,30,31,31]])
            self.assertFalse((root/"split/report.json").exists())

    def test_public_worker_binding_before_report_and_final_barrier(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "profile.json").write_text("{}")
            with patch("t12_paid_replay.check_public", side_effect=ValueError("wrong trace")):
                with self.assertRaisesRegex(ValueError, "wrong trace"):
                    self.collect(root / "failed", evidence={})
                self.assertFalse((root / "failed/report.json").exists())
            with patch("t12_paid_replay.check_public", return_value={"matchingPositions":98}):
                self.collect(root / "verified", evidence={})
                report = json.loads((root / "verified/report.json").read_bytes())
                self.assertEqual(report["workerReplay"]["matchingPositions"],98)
                with self.assertRaises(ValueError):
                    self.collect(root / "reorg", reorg=True, evidence={})
                self.assertFalse((root / "reorg/report.json").exists())

    def test_public_final_requires_four_consistent_tips_after_a_change(self):
        old, new, newer = [30]*4, [31]*4, [32]*4
        split = [30,30,31,30]
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "profile.json").write_text("{}")
            for i, readings in enumerate(([old,split], [old,new,newer], [old,new,split])):
                out = root / str(i)
                with self.subTest(i=i), self.assertRaisesRegex(ValueError, "selected tip"):
                    self.collect(out,tips=readings)
                self.assertFalse((out / "report.json").exists())
            result = self.collect(root / "settled",tips=[old,new,new])
            self.assertEqual([node["sink"] for node in result["fleet"]["nodes"]],[h(31)]*4)

    def test_outage_requires_same_model_and_accepted_emergency_window(self):
        spec = dict(genesis=h(24), beforeBlue=0, model=h(25),
                    args=["manifest", "digest", "economics", "--tb1-generation-rules", "rules", "pin"])
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            self.collect(root / "ok", outage=spec)
            for field, value in (("beforeBlue", 1), ("model", h(20)), ("genesis", t12.GENESIS)):
                with self.assertRaises(ValueError):
                    self.collect(root / field, outage={**spec, field: value})
            with self.assertRaisesRegex(ValueError, "emergency window"):
                self.collect(root / "late", outage=spec, change=lambda c, r, v, s: v["restart"].update(until=95))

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
            self.assertEqual(post["final"]["postFinal"]["noticeUntilDaa"], 3886)
            report = self.collect(root / "ok")
            self.assertEqual(len(report["fleet"]["nodes"]), 4)
            self.assertEqual(json.loads((root / "ok/report.json").read_text()), report)

    def test_requires_matching_approval_duty_original_clock_and_final_parent(self):
        def deadline(daa):
            def change(checkpoint, report, verified, scores):
                report["deadline"] = verified["deadline"] = daa
            return change

        cases = [
            ("requested profile bytes", lambda c, r, v, s: r.pop("profileSha256")),
            ("requested profile bytes", lambda c, r, v, s: v.update(profileSha256="ef"*32)),
            ("Final duty", lambda c, r, v, s: v["g14Approval"].update(duty=h(20))),
            ("G14 approval DAA", lambda c, r, v, s: v["g14Approval"].update(daa=101)),
            ("exact unsigned integer", deadline(True)),
            ("original deadline", deadline(102)),  # Approval at the exclusive cut.
            ("ReplayVerified Final", deadline(104)),
            ("ReplayVerified Final", lambda c, r, v, s: v.update(postFinal={})),
            ("Original, G14 and Final", lambda c, r, v, s: v["winner"].update(originalDaa=102)),
            ("Final DAA", lambda c, r, v, s: c.update(parentDaa=102)),
            ("Final DAA", lambda c, r, v, s: s.update({h(2): 104})),
        ]
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "profile.json").write_text("{}")
            for index, (message, change) in enumerate(cases):
                with self.subTest(index=index):
                    output = root / str(index)
                    with self.assertRaisesRegex(ValueError, message):
                        self.collect(output, change=change)
                    self.assertFalse((output / "report.json").exists())

    def test_profile_is_one_bounded_regular_file(self):
        with tempfile.TemporaryDirectory() as root:
            profile = Path(root) / "override.json"
            profile.write_bytes(b"{}")
            self.assertEqual(t12.public_profile_bytes(profile), b"{}")
            alias = Path(root) / "alias"
            alias.symlink_to(profile)
            with self.assertRaises(OSError):
                t12.public_profile_bytes(alias)
            with profile.open('wb') as stream:
                stream.truncate((4 << 20)+1)
            with self.assertRaisesRegex(ValueError, "profile size"):
                t12.public_profile_bytes(profile)

    def test_ticket_vectors_and_strict_target(self):
        for vector in VECTORS:
            winner = winner_report(vector)
            value = int(winner["ticket"], 16)
            t12.verify_winner(dict(winner, target=f"{value+1:066x}"), vector["attempt"])
            with self.assertRaisesRegex(ValueError, "misses"):
                t12.verify_winner(dict(winner, target=f"{value:066x}"), vector["attempt"])
            with self.assertRaisesRegex(ValueError, "four roots"):
                t12.verify_winner(dict(winner, roots=list(reversed(winner["roots"]))), vector["attempt"])
