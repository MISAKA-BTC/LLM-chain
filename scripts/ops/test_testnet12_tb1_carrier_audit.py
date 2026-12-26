import json
from hashlib import sha256
import unittest

from testnet12_tb1_carrier_audit import LIFECYCLE, LIMIT, RC3, review


def digest(n):
    return f"{n:0128x}"


def raw(obj):
    return json.dumps(obj).encode()


class CarrierAudit(unittest.TestCase):
    def setUp(self):
        self.rows = [[digest(i+2), i+20, i//2, i, digest(i+1), 1, 8] for i in range(311)]
        self.rows[10][5] = 3
        peers = [dict(RC3, peer=str(i), importEpoch=0) for i in range(4)]
        def anchor(row):
            point = dict(block=row[0], blue=row[1], daa=row[2], parent=row[4])
            return [[peer, point, [row[0]]] for peer in peers]
        self.chain = dict(diagnosticOnly=True, peers=peers, trace=self.rows,
                          anchors=[anchor(self.rows[0]), anchor(self.rows[-1])])
        self.subnets = dict(diagnosticOnly=True, peers=peers,
                            subnets={"0": [], "10": [LIFECYCLE]*2, "310": []})
        self.blocks = [dict(block=r[0], extraLen=0, marker="empty", tx=[]) for r in self.rows]
        self.txs = self.blocks[10]["tx"]
        self.txs.extend(dict(tag=tag+"00"*5, mass=[50, (LIMIT-30252)//2, 1], inputs=[digest(i+400)+":0"])
                        for i, tag in enumerate(("010031", "010032")))
        self.carriers = dict(diagnosticOnly=True, peers=peers, trace=self.blocks,
                             source=sha256(raw(self.chain)).hexdigest())
        def source(n):
            return dict(inputs=[dict(outpoint=digest(n)+":0")])
        self.summary = dict(initialRecoveryInput=source(500),
                            seats=[dict(initialInput=source(i+501)) for i in range(4)])

    def check_capture(self):
        return review(*(raw(v) for v in (self.chain, self.subnets, self.carriers, self.summary)))

    def test_joint_carriers_need_history_covering_the_first_role_phase(self):
        self.assertIsNone(self.check_capture()['sharedFirstJobScreen'])
        for i in range(311,342):
            self.rows.append([digest(i+2), i+20, i//2, i, digest(i+1), 1, 8])
            self.blocks.append(dict(block=digest(i+2), extraLen=0, marker="empty", tx=[]))
        self.subnets['subnets']['341'] = self.subnets['subnets'].pop('310')
        for _, point, parents in self.chain['anchors'][1]:
            last = self.rows[-1]
            point.update(block=last[0], blue=last[1], daa=last[2], parent=last[4])
            parents[:] = [last[0]]
        self.carriers['source'] = sha256(raw(self.chain)).hexdigest()
        report = self.check_capture()['sharedFirstJobScreen']
        self.assertEqual(report['origins'], 1)
        self.assertEqual(report['outcomes']['exclusiveControlsWithStageMass'], {'carrierRoomOnly':1})
        self.assertFalse(report['reserved'] or report['signingAuthorized'])

    def test_vss_capacity_on_fixed_g1_preserves_exclusive_opening(self):
        def evaluate():
            return self.check_capture()["fixedBlueTimingOnly"]["trials"]["common"]
        def move(index):
            self.blocks[index]["tx"], self.blocks[10]["tx"] = self.txs, []
            self.rows[10][5], self.rows[index][5] = 1, 3
            self.subnets["subnets"][str(index)] = self.subnets["subnets"].pop("10")
            self.carriers["source"] = sha256(raw(self.chain)).hexdigest()
        move(87)  # PANEL correction, exactly 16 available edges.
        self.txs[0]["mass"][1] = LIMIT - 50124 - self.txs[1]["mass"][1]
        key = "exclusiveControlsWithStageMass"
        result = evaluate()
        self.assertEqual(result["conservativeHeader"]["openingAfterTiming"], {"occupiedStage": 2})
        self.assertEqual(result[key]["openingAfterTiming"], {"headerRoomOnly": 2})
        self.txs[0]["mass"][1] += 1
        self.assertEqual(evaluate()[key]["openingAfterTiming"], {"occupiedStage": 2})

    def test_committed_header_sensitivity_is_limited_to_vss(self):
        self.rows[0][6] = self.rows[87][6] = 6
        self.carriers["source"] = sha256(raw(self.chain)).hexdigest()
        result = self.check_capture()["fixedBlueTimingOnly"]["trials"]["common"]
        self.assertEqual(result["exclusiveControlsWithStageMass"]["openingAfterTiming"],
                         {"occupiedRecovery": 1, "occupiedStage": 1})
        self.assertEqual(result["stageMassIncludingCommittedVss"]["openingAfterTiming"],
                         {"occupiedRecovery": 1, "headerRoomOnly": 1})

    def test_exact_mass_boundary_and_independent_trial(self):
        report = self.check_capture()
        measured = report["observed"]
        self.assertEqual(measured["prefixes"], {"ReceiptLicensedV2": 1, "SeatReadinessProvedV2": 1})
        self.assertEqual(measured["overlappingInitialInputs"], 0)
        self.assertEqual(measured["maxNonCoinbaseMass"], dict(compute=100, transient=LIMIT-30252, storage=2))
        self.assertTrue(report["diagnosticOnly"])
        for flag in ("admissionProven", "signingAuthorized", "publicRuleSelected"):
            self.assertFalse(report[flag])
        cases = report["unsignedEdgeTimingOnly"]["uniformExclusions"]
        self.assertEqual(cases["execFreeze"]["excludedBlocks"], 0)
        self.assertEqual(cases["roleFreeze"]["excludedBlocks"], 1)
        self.assertEqual(cases["allLifecycleExclusive"]["excludedBlocks"], 1)
        self.assertNotIn(digest(500), json.dumps(report))

    def test_overlap_is_observed_not_authorization(self):
        self.txs[1]["inputs"] = [digest(501)+":0", digest(500)+":0", digest(502)+":1"]
        self.txs[1]["tag"] = "01006e"+"00"*5
        report = self.check_capture()
        self.assertEqual(report["observed"]["overlappingInitialInputs"], 2)
        self.assertEqual(report["observed"]["prefixes"]["KernelRouteV1"], 1)
        self.assertFalse(report["admissionProven"])

    def test_unknown_prefix_or_marker_fails_closed(self):
        for tag in ("0100ff"+"00"*5, "010031", "zz"*8):
            self.txs[0]["tag"] = tag
            with self.assertRaisesRegex(ValueError, "prefix"):
                self.check_capture()
        self.txs[0]["tag"] = "010031"+"00"*5
        for name, length in (("unknown", 0), ("empty", 64), ("PALW", 64), ("empty", False)):
            self.blocks[4].update(marker=name, extraLen=length)
            with self.assertRaisesRegex(ValueError, "marker"):
                self.check_capture()

    def test_missing_body_and_duplicate_block(self):
        self.blocks[4] = self.blocks[5]
        with self.assertRaisesRegex(ValueError, "carrier"):
            self.check_capture()
        self.blocks.pop()
        with self.assertRaisesRegex(ValueError, "coverage"):
            self.check_capture()

    def test_unbound_source_or_repeated_peer(self):
        self.carriers["source"] = "0"*64
        with self.assertRaisesRegex(ValueError, "unbound"):
            self.check_capture()
        self.chain["peers"][1]["peer"] = self.chain["peers"][0]["peer"]
        self.carriers["source"] = sha256(raw(self.chain)).hexdigest()
        with self.assertRaisesRegex(ValueError, "distinct"):
            self.check_capture()

    def test_missing_transaction_or_subnet(self):
        tx = self.txs.pop()
        with self.assertRaisesRegex(ValueError, "carrier"):
            self.check_capture()
        self.txs.append(tx)
        del self.subnets["subnets"]["10"]
        with self.assertRaisesRegex(ValueError, "subnet"):
            self.check_capture()

    def test_invalid_mass_or_block_overflow(self):
        for mass in ([1, 1], [True, 1, 1], [0, 1, 1], [1, -1, 1], [1, 1, LIMIT], [1, LIMIT, 0]):
            self.txs[0]["mass"] = mass
            with self.assertRaisesRegex(ValueError, "mass"):
                self.check_capture()

    def test_duplicate_inputs_and_noncanonical_alias(self):
        self.txs[0]["inputs"] = self.txs[1]["inputs"]
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.check_capture()
        self.txs[0]["inputs"] = [digest(401)+":00"]
        with self.assertRaisesRegex(ValueError, "outpoint"):
            self.check_capture()

    def test_initial_inputs_must_be_five_distinct_references(self):
        self.summary["seats"][0]["initialInput"] = self.summary["initialRecoveryInput"]
        with self.assertRaisesRegex(ValueError, "reused"):
            self.check_capture()
        self.summary["seats"].pop()
        with self.assertRaisesRegex(ValueError, "four seat"):
            self.check_capture()

    def test_duplicate_json_key(self):
        with self.assertRaisesRegex(ValueError, "duplicate_json_key"):
            review(raw(self.chain), raw(self.subnets), b'{"trace":[], "trace":[]}', raw(self.summary))


if __name__ == "__main__":
    unittest.main()
