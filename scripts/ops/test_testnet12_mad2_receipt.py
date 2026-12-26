"""Reconstruct first-enrollment observations without signing or submitting any transaction."""
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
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
        self.txs = [dict(version=0, inputs=[dict(previousOutpoint=dict(transactionId="08"*64, index=i),
                                                 signatureScript="abcd", sigOpCount=1, sequence=0)],
                         outputs=[dict(value=1, scriptPublicKey="0000ac")], gas=0, lockTime=0, mass=42,
                         subnetworkId="4b" + "00"*19, payload=payload)
                    for i, payload in enumerate([manifest["mad2EnrollmentPayloadHex"], (b"MAD2BD01"+consent).hex()])]
        self.body = dict(transactions=self.txs, header=dict(hash=self.parent["block"], daaScore=cut+1, blueScore=60002,
                                                           acceptedIdMerkleRoot="a2"*64),
                         verboseData=dict(isChainBlock=True, isHeaderOnly=False, hash=self.parent["block"],
                                          selectedParentHash=self.parent["parent"]))
        self.refresh_commitments()

    def refresh_commitments(self):
        for tx in self.txs:
            tx["verboseData"] = dict(transactionId=follow.carrier.transaction_hash(tx, identifier=True),
                                     hash=follow.carrier.transaction_hash(tx), blockHash=self.parent["block"])
        self.ids = [tx["verboseData"]["transactionId"] for tx in self.txs]
        self.hashes = [tx["verboseData"]["hash"] for tx in self.txs]
        self.body["verboseData"]["transactionIds"] = self.ids
        self.body["header"]["hashMerkleRoot"] = follow.carrier.root(map(bytes.fromhex, self.hashes), follow.carrier.BODY).hex()
        self.group = dict(acceptingBlockHash=self.child["block"], acceptedTransactionIds=self.ids.copy())
        self.path = dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.child["block"]],
                         acceptedTransactionIds=[self.group])
        self.child["acceptedIdMerkleRoot"] = follow.carrier.chained(self.body["header"]["acceptedIdMerkleRoot"], self.ids)

    def read(self):
        peer = Mock()
        peer.call.side_effect = [self.path, dict(block=self.body)]
        with patch.object(follow, "selected", return_value=self.child), \
             patch.object(follow, "read_committed_court_rows", return_value=self.rows):
            return follow.registration_evidence(peer, self.parent, self.latest, self.stage, self.child)

    def intent(self):
        head = self.rows[gate.MAD2_EXACT["authority"]]
        return dict(version=1, child=self.parent["block"], importEpoch=0, packetBlake2b="a1"*64,
                    enrollment=dict(stageId=sha3_512(follow.DOMAIN + follow.encoded(self.stage)).hexdigest(),
                                    marker=head[64:128].hex(), reviewedParent="11"*64, parent=self.parent["parent"],
                                    deadlineExclusive=self.stage["activation_daa"]+first.SERVICE_DURATION,
                                    transactionIds=self.ids.copy(), transactionHashes=self.hashes.copy(),
                                    feeInputs=[deepcopy(tx["inputs"][0]["previousOutpoint"]) for tx in self.txs]))

    def test_rust_reservation_file(self):
        # Exact bytes from the b342f8b985 first_submission restart fixture, no live packet.
        path = follow.SERVICE_SEATS.parent / "testnet12-fence-30835-rc1/first-submit-fixture-297.json"
        pin = "5c6c94d8063cee5b4d9489176ed21133aaf7777a4c101931a0dfb041be4b9484"
        record = follow.load_intent(path, pin, blake2b(b"first").hexdigest(), 3)
        def h(n):
            return (bytes(56) + n.to_bytes(8, "little")).hex()
        self.assertEqual(record["child"], h(20))
        self.assertEqual(record["enrollment"], dict(
            stageId=h(1), reviewedParent=h(2), parent=h(3), deadlineExclusive=9999, marker=h(4),
            transactionIds=[h(5), h(6)], transactionHashes=[h(7), h(8)],
            feeInputs=[dict(transactionId=h(9), index=n) for n in (0, 1)]))

    def test_pin_local_reservation(self):
        data = self.intent()
        raw = json.dumps(data).encode()
        pin = sha256(raw).hexdigest()
        self.assertEqual(follow.read_intent(raw, pin, "a1"*64, 0), dict(data, sha256=pin))
        for pins in [(pin, "a1"*64, 1), (pin, "a1"*64, False), (pin, "a2"*64, 0), ("a3"*32, "a1"*64, 0)]:
            with self.assertRaises(ValueError):
                follow.read_intent(raw, *pins)
        fees = data["enrollment"]["feeInputs"]
        for blob in [b'{"version":1,'+raw[1:], raw + b" "*8192, json.dumps(dict(data, version=True)).encode(),
                     json.dumps(dict(data, importEpoch=False)).encode(),
                     *(json.dumps(dict(data, enrollment=dict(data["enrollment"], feeInputs=rows))).encode()
                       for rows in ([fees[0]]*2, fees[:1], [fees[0], dict(fees[1], index=True)]))]:
            with self.assertRaises(ValueError):
                follow.read_intent(blob, sha256(blob).hexdigest(), "a1"*64, 0)

    def test_local_reservation_file(self):
        raw = json.dumps(self.intent()).encode()
        with TemporaryDirectory() as root:
            path = Path(root) / "testnet12-mad2-first-submit.json"
            pins = sha256(raw).hexdigest(), "a1"*64, 0
            path.write_bytes(raw)
            self.assertEqual(follow.load_intent(path, *pins)["sha256"], pins[0])
            other = path.rename(path.with_suffix(".other"))
            path.symlink_to(other)
            with self.assertRaises(OSError):
                follow.load_intent(path, *pins)
            path.unlink()
            os.mkfifo(path)
            with self.assertRaisesRegex(ValueError, "invalid first submission file"):
                follow.load_intent(path, *pins)

    def test_reserved_pair_lineage_and_inputs(self):
        original = follow.history(self.rows, self.stage, self.parent["daa"])
        auth = self.rows[gate.MAD2_EXACT["authority"]]
        record = dict(self.intent(), sha256="12"*32)
        item = record["enrollment"]
        source = Mock()
        source.call.return_value = dict(block=self.body)
        manifest = follow.read_manifest(self.stage["activation_daa"], follow.SERVICE_SEATS.read_bytes())
        pair = follow.registration_pair(source, self.parent, set(self.ids), self.stage, self.rows[self.key], manifest,
                                        child_root=self.child["acceptedIdMerkleRoot"])
        self.assertEqual(pair["transactionHashes"], item["transactionHashes"])
        coins = [dict(outpoint=follow.point(row), present=False) for row in item["feeInputs"]]
        result = dict(available=True, reserveBalances=[], outpoints=coins, sink=self.child["block"], virtualDaa=32100)
        peer = Mock()
        def read(change, answer=result):
            peer.call.return_value = answer
            with patch.object(follow, "selected", return_value=dict(parent="11"*64)):
                return follow.reconcile(peer, self.child, self.parent, original, auth, pair, change)
        self.assertFalse(read(record)["resendAuthorized"])
        for name in ("marker", "parent", "reviewedParent", "stageId", "deadlineExclusive",
                     "transactionHashes", "transactionIds", "feeInputs"):
            changed = deepcopy(record)
            old = item[name]
            changed["enrollment"][name] = old[::-1] if isinstance(old, list) else 99 if type(old) is int else "ef"*64
            with self.subTest(name=name), self.assertRaises(ValueError):
                read(changed)
        with self.assertRaises(ValueError):
            read(dict(record, child="ac"*64))
        for change in [dict(available=False), dict(sink="ab"*64), dict(outpoints=coins[:1]),
                       dict(outpoints=coins[::-1]), dict(outpoints=[coins[0], dict(coins[1], present=True)])]:
            with self.assertRaises(ValueError):
                read(record, dict(result, **change))

    def test_four_peers_compare_original_receipt(self):
        cp = dict(self.child, **gate.IDENTITY, parentDaa=self.parent["daa"], parentStateRoot=self.child["palwCommitment"])
        nodes = [dict(gate.IDENTITY, peer=str(i), importEpoch=1, selectedDaa=cp["daa"],
                      virtualDaa=cp["daa"], sink=cp["block"]) for i in range(4)]
        raw = self.rows[gate.MAD2_EXACT["authority"]]
        auth = dict(block=self.parent["block"], rosterMarker=raw[64:128].hex(), policy=raw[128:192].hex(),
                    version=int.from_bytes(raw[192:], "little"))
        bodies = [deepcopy(self.body) for _ in range(4)]
        peers = [Mock() for _ in bodies]
        record = dict(self.intent(), sha256="12"*32)
        item = record["enrollment"]
        coins = [dict(outpoint=follow.point(row), present=False) for row in item["feeInputs"]]
        inputs = dict(available=True, reserveBalances=[], outpoints=coins, sink=cp["block"], virtualDaa=cp["daa"])
        def run(**kwargs):
            for peer, body in zip(peers, bodies):
                peer.call.side_effect = lambda method, args=None, body=body: {
                    "getBlockDagInfo": dict(sink=cp["block"]), "getVirtualChainFromBlock": self.path,
                    "getPalwAcceptanceReads": inputs, "getBlock": dict(block=body)}[method]
            def selected(peer, block, *, with_acceptance=False):
                if block == self.parent["parent"]:
                    return dict(parent="11"*64)
                return {b["block"]: b for b in (self.parent, self.child)}[block]
            with patch.object(follow, "observe", return_value=dict(checkpoint=cp, nodes=nodes)), \
                 patch.object(follow, "selected", side_effect=selected), \
                 patch.object(follow, "model_status", return_value=(auth, dict(miningAuthorized=False))), \
                 patch.object(follow, "crossing", return_value=self.parent), \
                 patch.object(follow, "read_committed_court_rows", return_value=self.rows):
                return follow.collect(peers, gate.IDENTITY, self.stage, ["aa"*64], **kwargs)
        report = run()
        self.assertEqual(report["history"]["pair"]["acceptedAt"], cp["block"])
        self.assertEqual(report["matchingPeers"], 4)
        self.assertFalse(report["signingAuthorized"] or report["activationAllowed"] or report["miningAuthorized"])
        with self.assertRaisesRegex(ValueError, "boundary"):
            run(submission=record)
        with patch("testnet12_mad2_consent.audit", return_value=dict(ownerSignaturesIndependentlyVerified=True)):
            pins = dict(owner_stage_id=item["stageId"], submission=record)
            proof = run(**pins)["history"]["pair"]["submission"]
            self.assertTrue(proof["feeInputsAbsent"])
            self.assertNotIn("08"*64, json.dumps(proof))
            inputs["virtualDaa"] += 1
            with self.assertRaisesRegex(ValueError, "clock changed"):
                run(**pins)
            inputs["virtualDaa"] -= 1
            left, right = [t["verboseData"] for t in bodies[-1]["transactions"]]
            with patch.dict(right):
                del right["hash"]
                with self.assertRaisesRegex(ValueError, "signed first submission"):
                    run(**pins)
            with patch.dict(left), patch.dict(right):
                left["hash"], right["hash"] = right["hash"], left["hash"]
                with self.assertRaisesRegex(ValueError, "signed first submission"):
                    run(**pins)
            with patch.dict(right, hash="fe"*64), self.assertRaisesRegex(ValueError, "signed first submission"):
                run(**pins)
            with patch.object(follow, "history", return_value=dict(phase="boundary_only")):
                with self.assertRaisesRegex(ValueError, "unresolved"):
                    run(**pins)
        bodies[-1]["transactions"][0]["inputs"][0]["previousOutpoint"]["index"] = 24
        with self.assertRaisesRegex(ValueError, "signed first submission"):
            run()

    def test_same_daa_and_later_rotation(self):
        key = gate.MAD2_EXACT["authority"]
        self.latest[key] = bytes.fromhex("10"*128) + self.rows[key][128:]
        self.assertEqual(follow.history(self.latest, self.stage, 32005)["phase"], "registered")
        expected = tuple(self.ids)
        self.txs.reverse()
        self.refresh_commitments()
        result = self.read()
        self.assertEqual((result["enrollmentId"], result["consentId"]), expected)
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
        self.path["addedChainBlockHashes"].append("14"*64)
        self.path["acceptedTransactionIds"].append(dict(acceptingBlockHash="14"*64, acceptedTransactionIds=self.ids))
        for ids in [self.ids[:1], self.ids[1:], self.ids*2]:
            with patch.dict(self.group, acceptedTransactionIds=ids), self.assertRaises(ValueError):
                self.read()

    def test_signed_bytes_and_body_commitment_are_both_required(self):
        tx = self.txs[0]
        for target, change in [(tx, dict(mass=43)), (tx["inputs"][0], dict(signatureScript="cdab"))]:
            with self.subTest(change=change), patch.dict(target, change):
                self.assertEqual(follow.carrier.transaction_hash(tx, identifier=True), self.ids[0])
                with self.assertRaisesRegex(ValueError, "signed first submission"):
                    self.read()
                with patch.dict(tx["verboseData"], hash=follow.carrier.transaction_hash(tx)):
                    with self.assertRaisesRegex(ValueError, "wrong_first_body_root"):
                        self.read()

    def test_acceptance_includes_whole_group_not_just_pair(self):
        ids = ["dd"*64, *self.ids]
        with patch.dict(self.group, acceptedTransactionIds=ids):
            with self.assertRaisesRegex(ValueError, "wrong_first_acceptance_root"):
                self.read()
            root = follow.carrier.chained(self.body["header"]["acceptedIdMerkleRoot"], ids)
            with patch.dict(self.child, acceptedIdMerkleRoot=root):
                self.assertEqual(self.read()["enrollmentId"], self.ids[0])
                with patch.dict(self.body["header"], acceptedIdMerkleRoot="ee"*64):
                    with self.assertRaisesRegex(ValueError, "wrong_first_acceptance_root"):
                        self.read()

    def test_wrong_transaction_or_same_fee(self):
        for change in [dict(payload=self.txs[1]["payload"][:-2]+"01"), dict(inputs=self.txs[0]["inputs"]),
                       dict(inputs=[dict(self.txs[1]["inputs"][0], previousOutpoint=self.bond)]), dict(subnetworkId="00"*20),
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
                                         follow.read_manifest(32000, follow.SERVICE_SEATS.read_bytes()),
                                         child_root=self.child["acceptedIdMerkleRoot"])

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
