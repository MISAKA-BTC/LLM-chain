"""Four-peer MAD2 follow-up, with no network or signing."""
from copy import deepcopy
from hashlib import sha256, sha3_512
import json
import unittest
from unittest.mock import Mock, patch

import testnet12_mad2_follow as follow
from testnet12_mad2_follow import first, gate


def raw(d):
    return json.dumps(d, sort_keys=True).encode()


def digest(d):
    return sha256(raw(d)).hexdigest()


class FirstFollow(unittest.TestCase):
    def setUp(self):
        self.old = dict(palw_common_duty=dict(model_governance=dict(admission_plan="45"*64,
                                                                  service_until_exclusive=28714)))
        self.native = dict(gate.IDENTITY, network="testnet-12", identity=first.PRIOR_IDENTITY)
        self.anchor = dict(block="01"*64, blue_score=60000, daa_score=30200, palw_state="02"*64)
        self.stage = dict(genesis=gate.IDENTITY["genesis"], network=first.network_domain(gate.IDENTITY["genesis"]),
                          prior_params_id=gate.IDENTITY["params"], prior_schedule_id=gate.IDENTITY["schedule"],
                          prior_identity_id=first.PRIOR_IDENTITY, activation_daa=30203, version=1,
                          adoption_anchor=self.anchor, admission_plan="45"*64)
        self.block = bytes.fromhex("03"*64)
        self.parent = dict(block=self.anchor["block"], blue=60000, daa=30200)
        self.child = dict(block=self.block.hex(), parent=self.anchor["block"], daa=30204, blue=60001,
                          palwCommitment=self.anchor["palw_state"])
        self.rows = {gate.MAD2_EXACT["boundary"]: follow.encoded(self.stage)}
        self.rpc = Mock()
        self.rpc.call.return_value = dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.child["block"]])

    def test_pinned_old_and_successor_inputs_are_distinct(self):
        with patch.object(gate, "PROFILE_SHA256", digest(self.old)):
            def inputs(native, **opts):
                return follow.check_inputs(raw(self.old), raw(native), digest(native), **opts)
            self.assertEqual(inputs(self.native), (gate.IDENTITY, None))
            new = dict(self.old, palw_mad2_first=self.stage)
            opts = dict(successor=raw(new), successor_digest=digest(new))
            report = dict(self.native, params="05"*32, schedule="06"*32)
            self.assertEqual(inputs(report, **opts)[1], self.stage)
            with self.assertRaisesRegex(ValueError, "successor_ids"):
                inputs(self.native, **opts)
            with self.assertRaisesRegex(ValueError, "original_ids"):
                inputs(report)
            with self.assertRaisesRegex(ValueError, "wrong_successor_profile"):
                inputs(report, **dict(opts, successor_digest="00"*32))
            with self.assertRaisesRegex(ValueError, "wrong_native_receipt"):
                follow.check_inputs(raw(self.old), raw(report), digest(self.native), **opts)

    def test_registration_exclusive_term_and_opening(self):
        data = follow.encoded(self.stage)
        self.assertEqual(len(data), 442)
        stage_id = sha3_512(follow.DOMAIN + data).digest()
        record = gate.MAD2_EXACT["registration"]
        opening = gate.MAD2_PREFIX["opening"] + self.block
        generation = gate.MAD2_PREFIX["generation"] + self.block
        end = 30203 + 4096
        role = [bytes([i])*2592 for i in range(1, 13)]
        stamp = (9).to_bytes(8, "big") + (1).to_bytes(4, "big")
        network = bytes.fromhex(self.stage["network"])
        ballots = b"".join(role[:4])
        marker = sha3_512(b"MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1" + network + stamp + ballots).digest()
        def assignment(i):
            return sha3_512(b"MISAKA/private/MODEL_SAFETY/assignment/v1" + stamp + b"".join(role[i:i+4])).digest()
        body = self.block + (1).to_bytes(8, "big") + stamp + ballots
        body += b"".join(bytes([i])*68 + role[4+i] + role[8+i] + bytes(4627) for i in range(4))
        gen = (9).to_bytes(8, "little") + assignment(4) + assignment(8) + end.to_bytes(8,"little")
        auth = self.block + marker + self.block + (1).to_bytes(8, "little")
        self.rows.update({record: stage_id+self.block+(end-1).to_bytes(8,"little"),
                          gate.MAD2_EXACT["authority"]: auth, opening: len(body).to_bytes(4,"little")+body,
                          generation: gen})
        def read():
            return follow.history(self.rows, self.stage, end)
        self.assertEqual(read()["registrationDaa"], end-1)
        for k, v in [(record, stage_id+self.block+end.to_bytes(8,"little")),
                     (generation, bytes(136) + gen[-8:]), (generation, gen[:72]+gen[8:72]+gen[-8:]),
                     (gate.MAD2_EXACT["authority"], self.block*2 + auth[128:]),
                     (opening, bytes([1,0,0,0,1])), (opening, self.rows[opening][:88]+role[1]+self.rows[opening][2680:]),
                     (record, bytes(136)), (gate.MAD2_EXACT["authority"], b"present"), (generation, bytes(144)), (opening, b"\0"*4)]:
            with self.subTest(k=k), patch.dict(self.rows, {k:v}), self.assertRaises(ValueError):
                read()

    def test_commitment_precedes_registration_and_survives_term(self):
        self.assertEqual(follow.history({}, None, 30000)["phase"], "original")
        self.assertEqual(follow.history({}, self.stage, 30200)["phase"], "before_boundary")
        self.assertEqual(follow.history(self.rows, self.stage, 40000)["phase"], "boundary_only")
        for rows, stage, daa in [(self.rows, None, 30203), (self.rows, self.stage, 30202),
                                 ({}, self.stage, 30203), (self.rows, dict(self.stage,activation_daa=30204),30206),
                                 (dict(self.rows) | {b"MAD2/generation/":b""},self.stage,30203)]:
            with self.assertRaises(ValueError):
                follow.history(rows, stage, daa)

    def edge(self, rows):
        with patch.object(follow, "selected", side_effect=[self.parent, self.child]), \
                patch.object(follow, "read_committed_court_rows", return_value=rows):
            return follow.crossing(self.rpc, self.stage)

    def test_skip_and_reorg(self):
        self.assertEqual(self.edge({}), self.child)
        for changes in (dict(blue=60000), dict(daa=30202), dict(daa=30203+4096), dict(palwCommitment="11"*64)):
            with patch.dict(self.child,changes), self.assertRaisesRegex(ValueError,"wrong_first_crossing"):
                self.edge({})
        self.rpc.call.return_value["removedChainBlockHashes"] = [self.anchor["block"]]
        with self.assertRaisesRegex(ValueError,"anchor_not_selected"):
            self.edge({})

    def test_empty_history_marker_still_prevents_reuse(self):
        for marker in [*gate.MAD2_EXACT.values(), *gate.MAD2_PREFIX.values()]:
            with self.subTest(marker=marker), self.assertRaisesRegex(ValueError,"anchor_already_used"):
                self.edge({marker:b""})

    def test_explicit_genesis_authorization_does_not_require_a_yes_field_value(self):
        key = "05"*64
        model = dict(model=key, authorized=True, miningAuthorized=True, effectiveAdmissionYes=None,
                     marketExists=True, marketMigrationPending=False, marketMigrationWaitingClaim=None,
                     stopped=False, burnPaused=False, selectedEpochAllocation=None, selectedAllocationEpoch=7,
                     nextAllocationBoundaryDaa=31000)
        def read():
            value = dict(kind="palwMad2Admission", selectedBlock=self.child["block"], selectedDaa=30204,
                         nowDaa=30205, commonAdmissionActive=True, authorityEnrolled=True, model=model,
                         authority=dict(version=1,block=self.block.hex(),rosterMarker="04"*64,policy="05"*64))
            self.rpc.call.return_value = dict(available=True, found=True, nowDaa=30205, viewJson=json.dumps(value))
            return follow.model_status(self.rpc,key,self.child,30204)[1]
        self.assertTrue(read()["miningAuthorized"])
        digest = read()["modelViewSha256"]
        with patch.dict(model, latestDecision={"marker": "cc"*64}):
            self.assertNotEqual(digest, read()["modelViewSha256"])
        for change in (dict(authorized=False), dict(stopped=True), dict(burnPaused=True)):
            with patch.dict(model, change), self.assertRaisesRegex(ValueError, "contradictory_model_authorization"):
                read()
        self.assertIsNone(read()["selectedEpochAllocation"])
        model["selectedEpochAllocation"] = dict(epoch=7,epochStartDaa=30000,availableSompi=1,availableBlockUnits=None)
        self.assertIsNone(read()["selectedEpochAllocation"]["availableBlockUnits"])
        for change in (dict(miningAuthorized=1), dict(nextAllocationBoundaryDaa=30204),
                       dict(selectedEpochAllocation=dict(epoch=6,epochStartDaa=30000,availableSompi=1,availableBlockUnits=1))):
            with patch.dict(model,change), self.assertRaises(ValueError):
                read()

    def test_old_clock_absence_is_unknown_for_original_profile_only(self):
        cp = dict(self.child, **gate.IDENTITY)
        key = "05"*64
        model = dict(model=key, authorized=False, miningAuthorized=False, effectiveAdmissionYes=None,
                     marketExists=True, marketMigrationPending=False, marketMigrationWaitingClaim=None,
                     stopped=False, burnPaused=False, selectedEpochAllocation=None, selectedAllocationEpoch=None,
                     nextAllocationBoundaryDaa=None)
        def read(**attrs):
            row = dict(kind="palwMad2Admission", selectedBlock=cp["block"], selectedDaa=30204,
                       nowDaa=30205, authorityEnrolled=False, authority=None, model=model, **attrs)
            self.rpc.call.return_value = dict(available=True, found=True, nowDaa=30205, viewJson=json.dumps(row))
            return follow.model_status(self.rpc, key, cp, 30204)[1]
        self.assertIsNone(read()["commonAdmissionActive"])
        with self.assertRaises(ValueError):
            read(commonAdmissionActive=None)
        cp["schedule"] = "ff"*32
        with self.assertRaises(ValueError):
            read()
        self.assertFalse(read(commonAdmissionActive=False)["commonAdmissionActive"])

    def test_pinned_parent_cannot_be_passed(self):
        def read(cp):
            return follow.pending_anchor(cp, self.parent["block"], 30200, 60000)
        self.assertTrue(read(self.parent))
        self.assertFalse(read(dict(self.child, blue=59999, daa=30200)))
        for cp in (dict(self.parent, blue=59999), dict(self.child, daa=30200),
                   dict(self.child, blue=59999, daa=30201), dict(self.child, blue=60000, daa=30200)):
            with self.assertRaises(ValueError):
                read(cp)

    def test_authority_origin_and_rotation(self):
        old = dict(block="01"*64, rosterMarker="02"*64, policy="03"*64, version=1)
        current = dict(old, block=self.child["block"], rosterMarker="04"*64)
        rows = {gate.MAD2_EXACT["authority"]: bytes.fromhex("01"*64+"02"*64+"03"*64)+(1).to_bytes(8,"little")}
        def check(state, receipt, daa=30204):
            follow.authority_transition(state, receipt, dict(self.child, daa=daa), self.stage)
        check(rows, old)
        check(rows, current)
        check({}, current, 30203)
        for state, receipt, daa in (({}, current, 30202), ({}, current, 30203+4096), ({}, old, 30204),
                                    (rows, dict(current, version=2), 30204), (rows, dict(old, rosterMarker="04"*64), 30204),
                                    (rows, dict(current, policy="04"*64), 30204), (rows, dict(old, block="05"*64), 30204)):
            with self.assertRaises(ValueError):
                check(state, receipt, daa)

    def test_four_peer_stability(self):
        cp = dict(self.child, **gate.IDENTITY, parentDaa=30200, parentStateRoot=self.child["palwCommitment"])
        nodes = [dict(gate.IDENTITY,peer=str(n),importEpoch=1,selectedDaa=30204,virtualDaa=30204,sink=cp["block"])
                 for n in range(4)]
        before = dict(checkpoint=cp,nodes=nodes)
        after = deepcopy(before)
        self.rpc.call.return_value = dict(sink=cp["block"])
        def read(different=False, rows=None):
            def model(peer,*_):
                return None, dict(miningAuthorized=different and peer is self.rpc)
            with patch.object(follow,"observe",side_effect=[before,after]), \
                    patch.object(follow,"selected",return_value=self.parent), \
                    patch.object(follow,"model_status",side_effect=model), \
                    patch.object(follow,"read_committed_court_rows",return_value=rows or {}):
                return follow.collect([self.rpc,Mock(),Mock(),Mock()],gate.IDENTITY,None,["aa"*64])
        self.assertFalse(read()["activationAllowed"])
        with self.assertRaisesRegex(ValueError,"peer_views_differ"):
            read(True)
        with self.assertRaisesRegex(ValueError,"lost_authority"):
            read(rows={gate.MAD2_EXACT["authority"]: self.block*3+(1).to_bytes(8,"little")})
        with patch.dict(after["nodes"][2],importEpoch=True), self.assertRaisesRegex(ValueError,"tip_changed"):
            read()
        with patch.dict(after["nodes"][3],importEpoch=2), self.assertRaisesRegex(ValueError,"import_or_tip_changed"):
            read()
        with patch.dict(after["nodes"][2],schedule="bb"*32), self.assertRaisesRegex(ValueError,"wrong_live_profile"):
            read()
