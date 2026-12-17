"""Reconstruct first-enrollment observations without signing or submitting any transaction."""
from copy import deepcopy
from hashlib import sha3_512
import struct
import unittest
from unittest.mock import Mock, patch

import testnet12_mad2_follow as follow
from testnet12_mad2_follow import first, gate


class RegistrationReceipt(unittest.TestCase):
    def setUp(self):
        cut = 32000
        manifest = follow.read_manifest(cut, follow.SERVICE_SEATS.read_bytes())
        self.stage = dict(genesis=gate.IDENTITY["genesis"], network=first.network_domain(gate.IDENTITY["genesis"]),
                          prior_params_id=gate.IDENTITY["params"], prior_schedule_id=gate.IDENTITY["schedule"],
                          prior_identity_id=first.PRIOR_IDENTITY, activation_daa=cut, version=1,
                          adoption_anchor=dict(block="01"*64, blue_score=60000, daa_score=cut-1, palw_state="02"*64),
                          admission_plan=manifest["planId"])
        self.parent = dict(block="03"*64, parent="02"*64, daa=cut+1, blue=60002)
        self.child = dict(block="04"*64, parent="03"*64, daa=cut+1, blue=60003, palwCommitment="05"*64)
        seats = manifest["serviceSeats"]
        self.bond = seats[0]["bond"]
        terms = bytes.fromhex(manifest["mad2TermsHex"])
        def role(s):
            b = s["bond"]
            # Dummy signature bytes for framing only. Native signature checks are independent.
            return (bytes.fromhex(b["transactionId"]) + struct.pack("<I", b["index"])
                    + bytes.fromhex(s["stopKeyHex"] + s["resumeKeyHex"]) + bytes(4627))
        consent = b"".join(map(role, seats))
        self.offset = 4 + len(terms)
        opening = terms + consent
        def assignment(key):
            keys = b"".join(bytes.fromhex(s[key]) for s in seats)
            return sha3_512(b"MISAKA/private/MODEL_SAFETY/assignment/v1" + terms[72:84] + keys).digest()
        marker = sha3_512(b"MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1"
                          + bytes.fromhex(self.stage["network"]) + terms[72:]).digest()
        boundary = follow.encoded(self.stage)
        block = bytes.fromhex(self.parent["block"])
        self.key = gate.MAD2_PREFIX["opening"] + block
        self.rows = {
            gate.MAD2_EXACT["boundary"]: boundary,
            gate.MAD2_EXACT["registration"]: sha3_512(follow.DOMAIN + boundary).digest() + block + struct.pack("<Q", cut+1),
            gate.MAD2_EXACT["authority"]: block + marker + terms[:64] + terms[64:72][::-1],
            gate.MAD2_PREFIX["generation"] + block: terms[72:80][::-1] + assignment("stopKeyHex")
                + assignment("resumeKeyHex") + struct.pack("<Q", cut + first.SERVICE_DURATION),
            self.key: struct.pack("<I", len(opening)) + opening,
        }
        release = cut + 4096 + 64
        for i, seat in enumerate(seats):
            suffix = block + struct.pack(">I", i)
            due = gate.MAD2_PREFIX["due"] + struct.pack(">Q", release) + suffix
            self.rows[due] = block + struct.pack("<I", i)
            self.rows[gate.MAD2_PREFIX["activity"] + suffix] = struct.pack("<Q", cut+1)
            self.rows[gate.MAD2_PREFIX["seat"] + suffix] = (bytes([i+1])*64 + role(seat)[:68]
                                                          + struct.pack("<QQ", 20_165_333_013, release))
        self.latest = self.rows.copy()
        self.ids = ["06"*64, "07"*64]
        self.group = dict(acceptingBlockHash=self.child["block"], acceptedTransactionIds=self.ids.copy())
        self.path = dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.child["block"]],
                         acceptedTransactionIds=[self.group])
        self.txs = [dict(inputs=[dict(previousOutpoint=dict(transactionId="08"*64, index=i))],
                         verboseData=dict(transactionId=self.ids[i], blockHash=self.parent["block"]),
                         subnetworkId="4b" + "00"*19, payload=payload)
                    for i, payload in enumerate([manifest["mad2EnrollmentPayloadHex"], (b"MAD2BD01"+consent).hex()])]
        self.body = dict(transactions=self.txs, header=dict(hash=self.parent["block"], daaScore=cut+1, blueScore=60002),
                         verboseData=dict(isChainBlock=True, isHeaderOnly=False, hash=self.parent["block"],
                                          transactionIds=self.ids, selectedParentHash=self.parent["parent"]))

    def read(self):
        peer = Mock()
        peer.call.side_effect = [self.path, dict(block=self.body)]
        with patch.object(follow, "selected", return_value=self.child), \
             patch.object(follow, "read_committed_court_rows", return_value=self.rows):
            return follow.registration_evidence(peer, self.parent, self.latest, self.stage, self.child)

    def test_four_peers_compare_original_receipt(self):
        cp = dict(self.child, **gate.IDENTITY, parentDaa=self.parent["daa"], parentStateRoot=self.child["palwCommitment"])
        nodes = [dict(gate.IDENTITY, peer=str(i), importEpoch=1, selectedDaa=cp["daa"],
                      virtualDaa=cp["daa"], sink=cp["block"]) for i in range(4)]
        raw = self.rows[gate.MAD2_EXACT["authority"]]
        auth = dict(block=self.parent["block"], rosterMarker=raw[64:128].hex(), policy=raw[128:192].hex(),
                    version=int.from_bytes(raw[192:], "little"))
        bodies = [deepcopy(self.body) for _ in range(4)]
        peers = [Mock() for _ in bodies]
        def run():
            for peer, body in zip(peers, bodies):
                peer.call.side_effect = lambda method, args=None, body=body: {
                    "getBlockDagInfo": dict(sink=cp["block"]), "getVirtualChainFromBlock": self.path,
                    "getBlock": dict(block=body)}[method]
            def selected(peer, block):
                return {b["block"]: b for b in (self.parent, self.child)}[block]
            with patch.object(follow, "observe", return_value=dict(checkpoint=cp, nodes=nodes)),                  patch.object(follow, "selected", side_effect=selected),                  patch.object(follow, "model_status", return_value=(auth, dict(miningAuthorized=False))),                  patch.object(follow, "crossing", return_value=self.parent),                  patch.object(follow, "read_committed_court_rows", return_value=self.rows):
                return follow.collect(peers, gate.IDENTITY, self.stage, ["aa"*64])
        report = run()
        self.assertEqual(report["history"]["pair"]["acceptedAt"], cp["block"])
        self.assertEqual(report["matchingPeers"], 4)
        self.assertFalse(report["signingAuthorized"] or report["activationAllowed"] or report["miningAuthorized"])
        bodies[-1]["transactions"][0]["inputs"][0]["previousOutpoint"]["index"] = 24
        with self.assertRaisesRegex(ValueError, "peer_views_differ"):
            run()

    def test_same_daa_and_later_rotation(self):
        key = gate.MAD2_EXACT["authority"]
        self.latest[key] = bytes.fromhex("10"*128) + self.rows[key][128:]
        self.assertEqual(follow.history(self.latest, self.stage, 32005)["phase"], "registered")
        self.txs.reverse()
        self.ids.reverse()
        result = self.read()
        self.assertEqual((result["enrollmentId"], result["consentId"]), ("06"*64, "07"*64))
        self.assertEqual(result["matchedSeats"], 4)
        self.assertFalse(result["ownerSignaturesIndependentlyVerified"])

    def test_reorg_or_wrong_successor(self):
        for obj, change in [(self.path, dict(removedChainBlockHashes=["11"*64])),
                            (self.group, dict(acceptingBlockHash="12"*64)), (self.child, dict(parent="13"*64)),
                            (self.child, dict(blue=60002)), (self.body["verboseData"], dict(isChainBlock=False)),
                            (self.body["verboseData"], dict(isHeaderOnly=True))]:
            with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                self.read()

    def test_both_ids_required_in_first_group(self):
        self.path["acceptedTransactionIds"].append(dict(acceptingBlockHash="14"*64, acceptedTransactionIds=self.ids))
        for ids in [self.ids[:1], self.ids[1:], self.ids*2]:
            with patch.dict(self.group, acceptedTransactionIds=ids), self.assertRaises(ValueError):
                self.read()

    def test_wrong_transaction_or_same_fee(self):
        for change in [dict(payload=self.txs[1]["payload"][:-2]+"01"), dict(inputs=self.txs[0]["inputs"]),
                       dict(inputs=[dict(previousOutpoint=self.bond)]), dict(subnetworkId="00"*20),
                       dict(inputs=[]), dict(payload=self.txs[0]["payload"])]:
            with patch.dict(self.txs[1], change), self.assertRaises(ValueError):
                self.read()

    def test_bond_or_role_key_exchanged_between_seats(self):
        stride = 68 + 2*2592 + 4627
        for offset, length in [(0, 68), (68, 2592), (68+2592, 2592)]:
            data = bytearray(self.rows[self.key])
            start = self.offset + offset
            a, b = slice(start, start+length), slice(start+stride, start+stride+length)
            data[a], data[b] = data[b], data[a]
            with self.subTest(offset=offset), self.assertRaisesRegex(ValueError, "unexpected_first_service_seat"):
                follow.registration_pair(Mock(), self.parent, set(self.ids), self.stage, bytes(data),
                                         follow.read_manifest(32000, follow.SERVICE_SEATS.read_bytes()))

    def test_other_bond_in_body_and_opening(self):
        data = bytearray(self.rows[self.key])
        data[self.offset] ^= 1
        self.rows[self.key] = self.latest[self.key] = bytes(data)
        self.txs[1]["payload"] = (b"MAD2BD01"+data[self.offset:]).hex()
        with self.assertRaisesRegex(ValueError, "unexpected_first_service_seat"):
            self.read()

    def test_rotated_history_must_retain_first_opening(self):
        key = gate.MAD2_EXACT["authority"]
        self.latest[key] = bytes.fromhex("10"*128) + self.rows[key][128:]
        data = bytearray(self.rows[self.key])
        data[88] ^= 1
        self.latest[self.key] = bytes(data)
        self.assertEqual(follow.history(self.latest, self.stage, 32005)["phase"], "registered")
        with self.assertRaisesRegex(ValueError, "changed_first_registration_history"):
            self.read()

    def test_four_service_reservations_and_queue(self):
        for label in ("seat", "activity", "due"):
            keys = [k for k in self.rows if k.startswith(gate.MAD2_PREFIX[label])]
            self.assertEqual(len(keys), 4)
            for key in keys:
                with patch.dict(self.rows, {key: self.rows[key][:-1]}), self.assertRaises(ValueError):
                    self.read()
            if label != "seat":
                for key in keys:
                    del self.latest[key]
        self.assertEqual(self.read()["releaseDaa"], 36160)

    def test_operator_must_be_distinct_and_preserved(self):
        a, b, *_ = [k for k in self.rows if k.startswith(gate.MAD2_PREFIX["seat"])]
        self.latest[a] = self.rows[b][:64] + self.rows[a][64:]
        with self.assertRaisesRegex(ValueError, "wrong_service_reservation"):
            self.read()
        self.rows[a] = self.latest[a]
        with self.assertRaisesRegex(ValueError, "reused_service_operator"):
            self.read()

    def test_original_authority_required(self):
        key = gate.MAD2_EXACT["authority"]
        self.rows[key] = bytes.fromhex("10"*128) + self.rows[key][128:]
        with self.assertRaisesRegex(ValueError, "missing_original_authority"):
            self.read()
