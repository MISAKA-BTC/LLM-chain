import json
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_tb1_native_preview as p


TIP, SIDE, ANCHOR, ROOT = [c * 128 for c in "1234"]
POINT = dict(block=TIP, daa=32027, blue=130731, virtualDaa=32027)
CANDIDATE = dict(daa=32027, blue=130733, palwStateRoot=ROOT, parents=[TIP, SIDE])


class Native(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.resources = p.inputs()

    def rpc(self, change=None, reply=None):
        def call(name, args=None):
            if name == "getBlockDagInfo":
                return dict(network="testnet-12", sink=TIP, virtualParentHashes=[TIP, SIDE], virtualDaaScore=32027)
            if name == "getPalwNodeStatus":
                return dict(genesisHash=p.recovery.GENESIS)
            if name == "getServerInfo":
                return dict(isSynced=True)
            if name == "getBlock":
                return dict(block=dict(header=dict(hash=TIP, daaScore=32027, blueScore=130731)))
            if name == "getBlockTemplate":
                header = dict(daaScore=32027, blueScore=130733, parentsByLevel=[[SIDE, TIP]], palwStateRoot=ROOT)
                return dict(isSynced=True, block=dict(header=header | (change or {}),
                                                     transactions=[dict(subnetworkId="01"+"00"*19)]))
            self.assertEqual(name, "getPalwFenceSchedule")
            self.assertEqual(args["view"], "tb1-common-recovery-preview")
            tip, packet, daa, blue = args["key"].split("/")
            self.assertEqual((tip, daa, blue), (TIP, "32027", "130733"))
            body = bytes.fromhex(packet)[:1708]
            self.assertTrue(bytes.fromhex(packet)[1708:] == self.resources[0])
            assignment = p.recovery.hash_bytes(p.recovery.KEY_BOUND_RECOVERY_CONTEXT, body).hex()
            result = dict(point=TIP, candidateClock=[32027, 130733], committedRoot=ROOT,
                          assignment=assignment, commonRecoveryRuleset=body[64:96].hex())
            return dict(available=True, found=True, nowDaa=32027, viewJson=json.dumps(result | (reply or {})))
        return Mock(call=Mock(side_effect=call))

    def test_actual_roster_and_two_different_unsigned_schedules(self):
        trials = [p.preview(self.rpc(), n, POINT, CANDIDATE, ANCHOR, self.resources) for n in p.MODES]
        for field in ("firstSuccessor", "bodySha256"):
            self.assertEqual(len({r[field] for r in trials}), 2)
        for result in trials:
            self.assertTrue(result["native"]["lifecycleSlotClear"])
            self.assertEqual(result["packingLowerBound"]["threeSignatures"], 5)
            self.assertTrue(result["original"]["fitsEarliestOriginal"])
            self.assertIsNone(result["externalMass"]["protectedRequirements"])
            self.assertEqual(result["initial"]["latestPossibleFinalDaa"], 32240)
            for kind, report in result["calendars"].items():
                self.assertEqual(report["additionalPartitionBytes"], 0)
                self.assertEqual(any(s["additionalReadBytes"] for s in report["stages"].values()), kind == "general")

    def test_template_changed_between_trials(self):
        for delta in (dict(parentsByLevel=[[TIP]]), dict(parentsByLevel=[[TIP, SIDE, SIDE]]),
                      dict(blueScore=130734), dict(daaScore="32027"), dict(palwStateRoot=TIP)):
            rpc = self.rpc(change=delta)
            with self.subTest(delta=delta), self.assertRaisesRegex(ValueError, "pinned candidate"):
                p.preview(rpc, "dense", POINT, CANDIDATE, ANCHOR, self.resources)
            self.assertFalse(any(c.args[0] == "getPalwFenceSchedule" for c in rpc.call.call_args_list))

    def test_recheck_after_preview_rejects_same_sink_changes(self):
        # The preview can succeed on one view while the final clock, parent
        # set or singleton availability has changed. Reordering is harmless.
        for change in ("order", "transfer", "slot", "root", "blue", "daa", "virtual", "parents",
                       "sync", "network", "missing", "duplicate", "replaced"):
            with self.subTest(change=change):
                source = self.rpc()
                seen = []
                def read(name, args=None):
                    row = source.call(name, args)
                    if name == "getPalwFenceSchedule":
                        seen.append(name)
                    elif seen and name == "getBlockTemplate":
                        h = row["block"]["header"]
                        if change == "order":
                            h["parentsByLevel"][0].reverse()
                        if change in ("transfer", "slot"):
                            sub = "00" if change == "transfer" else "4b"
                            row["block"]["transactions"].append(dict(subnetworkId=sub+"00"*19))
                        if change == "sync":
                            row["isSynced"] = False
                        if change == "root":
                            h["palwStateRoot"] = ANCHOR
                        if change == "blue":
                            h["blueScore"] += 1
                        if change == "daa":
                            h["daaScore"] += 1
                        if change == "replaced":
                            h["parentsByLevel"] = [[TIP, ANCHOR]]
                    elif seen and name == "getBlockDagInfo":
                        if change in ("daa", "virtual"):
                            row["virtualDaaScore"] += 1
                        if change == "network":
                            row["network"] = "testnet-11"
                        if change == "missing":
                            del row["virtualParentHashes"]
                        if change in ("parents", "replaced"):
                            row["virtualParentHashes"] = [TIP, ANCHOR]
                        if change == "duplicate":
                            row["virtualParentHashes"].append(SIDE)
                    return row
                rpc = Mock(call=Mock(side_effect=read))
                if change in ("order", "transfer"):
                    p.preview(rpc, "dense", POINT, CANDIDATE, ANCHOR, self.resources)
                else:
                    with self.assertRaises(ValueError):
                        p.preview(rpc, "dense", POINT, CANDIDATE, ANCHOR, self.resources)
                self.assertEqual(seen, ["getPalwFenceSchedule"])

    def test_native_reply_must_bind_request(self):
        for delta in (dict(assignment=ROOT), dict(commonRecoveryRuleset=ROOT), dict(point=SIDE),
                      dict(candidateClock=[32028, 130733])):
            with self.subTest(delta=delta), self.assertRaisesRegex(ValueError, "differs"):
                p.preview(self.rpc(reply=delta), "lead", POINT, CANDIDATE, ANCHOR, self.resources)

    def test_anchor_rechecked_at_finality_point(self):
        def response(anchor, stable, daa=32027):
            row = dict(point=TIP, anchor=anchor, stable=stable, parentFinalityPoint=ANCHOR)
            return dict(available=True, found=True, nowDaa=daa, viewJson=json.dumps(row))
        for answer in (response(ANCHOR, False), response(SIDE, True), response(ANCHOR, True, 32028),
                       dict(available=False)):
            with self.assertRaises(ValueError):
                p.stable_anchor(Mock(call=Mock(side_effect=[response(TIP, False), answer])), POINT)
        rpc = Mock(call=Mock(side_effect=[response(TIP, False), response(ANCHOR, True)]))
        self.assertEqual(p.stable_anchor(rpc, POINT), ANCHOR)
        self.assertEqual(rpc.call.call_args.args[1]["key"], TIP+"/"+ANCHOR)

    def test_key_binding_mutation(self):
        manifest, roster, a, b = p.sources()
        seats = [dict(row) for row in roster["seats"]]
        seats[0]["keyCommitment"] = ROOT
        with patch.object(p, "sources", return_value=(manifest, dict(roster, seats=seats), a, b)):
            with self.assertRaisesRegex(ValueError, "different public"):
                p.inputs()

    def test_distinct_peers_and_matching_reports(self):
        def sample(peer, resources):
            return dict(peer=peer), dict(test=peer != "d")
        with patch.object(p, "sample", sample):
            for peers in ("ab", "aba", "abcd"):
                with self.assertRaises(ValueError):
                    p.collect(list(peers))
            report = p.collect(list("abc"))
            self.assertTrue(report["previewOnly"])
            self.assertFalse(report["adopted"] or report["signingAuthorized"] or report["submitted"])

    def test_first_transition_is_decoded_from_both_packets(self):
        for mode in (*p.MODES, p.PACE, p.COMPACT, p.WINDOW, p.LATE_EXEC, p.MERGE_EXEC, p.POST_ENROLLMENT):
            report, body, opening = p._prepare(mode, POINT, CANDIDATE, ANCHOR, self.resources)
            commitment = report["firstSuccessor"]
            plan, stride = p.fixed_calendar(body, opening, CANDIDATE, commitment)
            self.assertEqual(stride[1], 368)
            if mode == p.POST_ENROLLMENT:
                expected = p.window_rounds()
                expected["EXEC"]["vssAndFreezeBlue"][-1] = 404
                expected["PANEL"]["vssAndFreezeBlue"][-1] = 421
                self.assertEqual(plan, expected)
                self.assertEqual(stride[0], 759)
            if mode in (p.LATE_EXEC, p.MERGE_EXEC):
                self.assertEqual(plan, p.late_exec_rounds())
                self.assertEqual(stride[0], 744 if mode == p.MERGE_EXEC else 736)
            with self.assertRaisesRegex(ValueError, "different successor opening"):
                p.fixed_calendar(
                    body, opening, CANDIDATE, "00"*64)

    def test_recommitted_asymmetric_first_transition_cannot_use_uniform_replay(self):
        import struct
        _, body, opening = p._prepare(p.LATE_EXEC, POINT, CANDIDATE, ANCHOR, self.resources)
        proposal, terms, _ = p.schedule(p.LATE_EXEC, ANCHOR, CANDIDATE, self.resources[1], self.resources[3])
        old = bytes.fromhex(proposal["rounds"]["ROLE"]["freezePolicy"])
        self.assertEqual(body.count(old), 1)
        for offset in (0, 128+48, 256+56, 384):
            changed = bytearray(opening)
            changed[offset] ^= 1
            commitment = p.recovery.hash_bytes("MISAKA/TB1/common-role/rolling-schedule/v1", changed)
            encoded = bytes.fromhex(terms["next_suite"]) + commitment + struct.pack(
                "<4QI", *(terms[k] for k in ("service_from_daa", "service_until_exclusive",
                                              "evidence_until_exclusive", "exposure_sompi", "max_candidates")))
            policy = p.recovery.hash_bytes("MISAKA/TB1/common-role/terms/v1", encoded)
            with self.assertRaisesRegex(ValueError, "different committed ROLE terms"):
                p.fixed_calendar(body, changed, CANDIDATE, commitment.hex())
            with self.assertRaisesRegex(ValueError, "nonuniform first successor"):
                p.fixed_calendar(body.replace(old, policy), changed, CANDIDATE, commitment.hex())
