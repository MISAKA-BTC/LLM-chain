import hashlib
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_devnet_resume import read_committed_court_rows
from tb1_role_release_observation import decode_role, four_observations


class RoleWitness(unittest.TestCase):
    assignment = bytes([9]) * 64

    def rows(self, *, held, court_debit=0):
        pairs, rows = [], {}
        a = self.assignment
        for seat in range(4):
            owner = bytes([seat + 1]) * 64
            bond = bytes([seat + 10]) * 64 + struct.pack("<I", seat)
            key = bond[:64] + bond[64:][::-1]
            pairs.append(owner + bond)
            index, cap = seat + 2, 100
            debit = court_debit if seat == 0 else 0
            remaining = cap - debit if held else 0
            suffix = a + bytes([seat])
            rows[b"L" + key + index.to_bytes(8, "big")] = (
                bond + owner + struct.pack("<Q", index) + a + struct.pack("<BQ?BQ", 5, remaining, False, held, 4))
            other = 1
            rows[b"L" + key + other.to_bytes(8, "big")] = (
                bond + owner + struct.pack("<Q", other) + bytes([43]) * 64 + struct.pack("<BQB?Q", 1, 4, 0, False, 0))
            rows[b"F" + key] = bond + owner + struct.pack("<2Q", remaining + 4, index)
            rows[b"TB1/held/" + key] = struct.pack("<Q", remaining)
            if held:
                rows[b"K\x07" + a + key] = bond + struct.pack("<Q", index)
                rows[b"TB1/common-service-due/v2/" + (40).to_bytes(8, "big") + suffix] = suffix
            if debit:
                case = bytes([8]) * 64
                offence = hashlib.sha3_512(b"MISAKA/TB1/common-duty/release-offence/v1" + suffix).digest()
                rows[b"TB1/common-release-conflict/v1/" + suffix] = case
                rows[b"TB1/common-release-filing/v1/" + suffix] = bytes([7]) * 64 + bytes(4)
                rows[b"BMR1/QF1/1/\x06" + offence] = (
                    a + case * 3 + bytes(64) + bond + struct.pack("<7QB2Q", index, 1, cap, debit, 0, debit, 24, 0, 0, 0))
        duty = b"".join(pairs) + struct.pack("<3Q", 30, 40, 100)
        pins = struct.pack("<5Q", 20, 2, 3, 4, 5)
        rows[b"TB1/common-service/v1/" + a] = duty
        rows[b"TB1/common-service-version/v2/" + a] = pins + hashlib.sha3_512(
            b"MISAKA/TB1/common-service-release/v2" + a + pins + duty).digest()
        return rows

    def test_pre_and_post_original_deadline_and_partial_court_debit(self):
        view = decode_role(self.rows(held=True), self.assignment.hex(), 39, 20)
        self.assertEqual([s["heldSompi"] for s in view["seats"]], [100] * 4)
        view = decode_role(self.rows(held=False, court_debit=37), self.assignment.hex(), 40, 20)
        self.assertEqual([s["releasedSompi"] for s in view["seats"]], [63, 100, 100, 100])
        with self.assertRaisesRegex(ValueError, "premature"):
            decode_role(self.rows(held=False), self.assignment.hex(), 39, 20)

    def test_refuses_substituted_version_and_missing_origin_lot(self):
        rows = self.rows(held=False)
        k = b"TB1/common-service-version/v2/" + self.assignment
        with self.assertRaisesRegex(ValueError, "commitment"):
            decode_role({**rows, k: bytes(104)}, self.assignment.hex(), 40, 20)
        del rows[next(key for key in rows if key.startswith(b"L"))]
        with self.assertRaisesRegex(ValueError, "original common-service lot"):
            decode_role(rows, self.assignment.hex(), 40, 20)

    def test_release_without_updating_original_source_is_rejected(self):
        rows = self.rows(held=False)
        key = next(key for key in rows if key.startswith(b"F"))
        source = rows[key]
        rows[key] = source[:132] + struct.pack("<Q", 104) + source[140:]
        with self.assertRaisesRegex(ValueError, "aggregate"):
            decode_role(rows, self.assignment.hex(), 40, 20)

    def test_proof_rows_are_bound_to_the_independently_supplied_header_root(self):
        native = self.rows(held=False)
        h = hashlib.blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
        h.update(struct.pack("<Q", len(native)))
        rows = []
        for key, value in sorted(native.items()):
            raw = bytes([212]) + struct.pack("<I", len(key)) + key
            rows.append(dict(key=raw.hex(), value=value.hex()))
            h.update(raw + struct.pack("<I", len(value)) + value)
        preimage = b"kernel-route/v1" + bytes(64) + h.digest()
        root = hashlib.blake2b(preimage, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
        proof = dict(available=True, collection="kernel-aux-v32", blockHash="chosen", header=dict(palwStateRoot=root),
                     rows=rows, statePreimage=preimage.hex())
        class Peer:
            def call(self, method, request=None):
                if method == "getPalwStateProof":
                    return proof
                if method == "getInfo":
                    return dict(isSynced=True, p2pId=str(id(self)))
                if method == "getPalwNodeStatus":
                    return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                                genesisHash="12" * 64, consensusParamsId="23" * 32, consensusScheduleId="34" * 32,
                                importSessionEpoch=1)
                if method == "getBlock":
                    h = request["hash"]
                    return dict(block=dict(header=dict(hash=h, daaScore=40, blueScore=80, palwStateRoot=root,
                                                       utxoCommitment="45" * 64),
                                           verboseData=dict(hash=h, selectedParentHash=parent, isChainBlock=True)))
                raise AssertionError(method)
        carrier, parent = "67" * 64, "78" * 64
        proof["blockHash"] = carrier
        cp = dict(block=carrier, parent=parent, parentStateRoot=root, palwCommitment=root, genesis="12" * 64,
                  params="23" * 32, schedule="34" * 32)
        peers = [Peer() for _ in range(4)]
        profile = dict(genesis=cp["genesis"], consensusParamsId=cp["params"], consensusScheduleId=cp["schedule"],
                       commonRoleReleaseV2=dict(descriptor=dict(genesis=cp["genesis"], activation_daa=20)))
        from palw_fleet_pin import identity
        fleet = dict(checkpoint=cp, nodes=[identity(peer) for peer in peers])
        view = four_observations(peers, fleet, self.assignment.hex(), profile, "RRRR", root)
        self.assertEqual([s["releasedSompi"] for s in view["seats"]], [100] * 4)
        with self.assertRaisesRegex(ValueError, "root mismatch"):
            four_observations(peers, fleet, self.assignment.hex(), profile, "RRRR", "89" * 64)
        rows[0]["value"] += "00"
        with self.assertRaisesRegex(ValueError, "do not match"):
            read_committed_court_rows(peers[0], cp)
