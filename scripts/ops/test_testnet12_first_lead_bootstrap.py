"""Synthetic, header-bound parent rows for the old selected RC3 interval."""
from copy import deepcopy
from io import BytesIO
import json
import struct
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_first_lead_history as history
import testnet12_first_lead_bootstrap as audit
from testnet12_parent46 import sized


def claims(rows):
    encoded = sized(b"claims") + struct.pack("<Q", len(rows))
    for key, value in rows.items():
        encoded += sized(bytes.fromhex(key)) + sized(value)
    root = audit.keyed(b"misaka-palw/state-v2/collection/v1", encoded)
    pre = b"\x16\0" + bytes(7*64) + b"\1" + struct.pack("<QI", 19, 1) + bytes(72 + 128) + root
    return dict(available=True, collection="claims", statePreimage=list(pre),
                rows=[dict(key=k, value=v.hex()) for k, v in rows.items()])


def envelope(seed):
    raw = bytearray(3270 + audit.ML_SIGNATURE_BYTES)
    raw[:6] = b"PAV2\x06\0"
    raw[6:70] = audit.DOMAIN
    raw[70] = seed
    raw[134:198] = bytes.fromhex(audit.CLASS)
    struct.pack_into("<I", raw, 266, audit.ML_PUBLIC_KEY_BYTES)
    struct.pack_into("<I", raw, 3266, audit.ML_SIGNATURE_BYTES)
    return list(raw)


class Peer:
    def __init__(self):
        self.blocks, self.tables, self.log = {}, {}, []

    def add(self, parent, daa, blue, *, rows=None, side=False, work=None, blues=(), reds=()):
        s = claims(rows or {})
        root = audit.keyed(b"misaka-palw/state-v2/state-root/v1", bytes(s["statePreimage"])).hex()
        h = dict(version=2, powAlgoId=6 if work else 8, palwCommitment=work or [],
                 parentsByLevel=[[parent, *blues, *reds]], hashMerkleRoot="01"*64,
                 acceptedIdMerkleRoot="02"*64, utxoCommitment="03"*64, timestamp=blue,
                 bits=100, nonce=0, daaScore=daa, blueScore=blue, blueWork="01", pruningPoint="04"*64,
                 evmPayloadHash="05"*64, evmCommitmentRoot="06"*64, overlayCommitmentRoot="07"*64,
                 palwStateRoot=root)
        key = audit.keyed(b"BlockHash64", audit.header_bytes(h, False, heartbeat=not work)).hex()
        h["hash"] = key
        self.blocks[key] = dict(header=h, verboseData=dict(hash=key, isChainBlock=not side,
            selectedParentHash=parent, mergeSetBluesHashes=[parent, *blues], mergeSetRedsHashes=list(reds)))
        self.tables[key] = dict(s, blockHash=key, header=h)
        return key

    def call(self, method, params=None):
        if method == "getInfo":
            result = dict(isSynced=True, p2pId=self.pin["peer"])
        elif method == "getPalwNodeStatus":
            result = dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                          consensusParamsId=self.pin["params"], consensusScheduleId=self.pin["schedule"],
                          importSessionEpoch=self.pin["importEpoch"], genesisHash=self.pin["genesis"])
        elif method == "getVirtualChainFromBlock":
            offset = self.path.index(params["startHash"])+1
            result = dict(removedChainBlockHashes=[], addedChainBlockHashes=self.path[offset:offset+2])
        elif method == "getBlock":
            result = dict(block=self.blocks[params["hash"]])
        elif method == "getPalwStateProof":
            result = self.tables[params["blockHash"]]
        else:
            raise AssertionError(method)
        self.log.append(dict(method=method, params=params, result=result))
        return result


class Bootstrap(TestCase):
    def setUp(self):
        f = history.History()
        f.setUp()
        p = Peer()
        parent = p.add("01"*64, 32505, 131797)
        first = p.add(parent, 32506, 131798)
        pin = patch.object(audit, "OPENING_BLOCK", first)
        pin.start()
        self.addCleanup(pin.stop)
        blue = p.add(first, 32506, 131799, side=True, work=envelope(1))
        red = p.add(first, 32506, 131799, side=True, work=envelope(2))
        accepted = p.add(first, 32506, 131800, blues=[blue], reds=[red])
        work = bytes(p.blocks[blue]["header"]["palwCommitment"])
        self.cid = audit.attempt_id(work[4:3266]).hex()
        prefix = b"\0" + bytes.fromhex(audit.CLASS) + bytes(68) + struct.pack("<QQBQ", 1, 32506, 0, 131800)
        last = p.add(accepted, 32799, 131801, rows={self.cid: prefix + bytes.fromhex(blue)})
        # A later absent claim must not erase an earlier accepted observation.
        stop = p.add(last, 32801, 131802)
        anchor = p.add(stop, 33099, 132997)
        p.path = [first, accepted, last, stop, anchor]
        f.old["point"].update(block=anchor, parent=stop, palwCommitment=p.blocks[anchor]["header"]["palwStateRoot"],
                              utxoCommitment="03"*64)
        f.old["opening"][0].update(block=first, blue=131798)
        f.old["allocation"]["tipBlock"] = f.old["budget"]["tipBlock"] = anchor
        self.before = f.fleet(f.old)
        self.peers = [deepcopy(p) for _ in self.before]
        for peer, (pin, _) in zip(self.peers, self.before):
            peer.pin = deepcopy(pin)

    def check(self):
        return audit.observe_fleet(self.peers, self.before)

    def test_same_daa_merge_and_disappearing_claim_are_recorded_separately(self):
        result = self.check()
        self.assertEqual(result["transitions"], 3)
        self.assertEqual(result["claimSnapshots"], 4)
        self.assertEqual(result["boundaryDaa"], 32801)
        self.assertEqual(result["targetClaims"][self.cid]["firstObservedAt"], self.peers[0].path[1])
        self.assertEqual([r["source"] for r in result["targetCarriers"]], ["blue", "red"])
        self.assertEqual(len(result["targetClaims"]), 1)
        self.assertEqual([r["sameClaimAndCarrierObserved"] for r in result["targetCarriers"]], [True, False])
        self.assertFalse(result["migrationAuthorized"] or result["lifetimeNonUseConfirmed"])
        for p in self.peers[1:]:
            self.assertNotIn("getPalwStateProof", [r["method"] for r in p.log])
        saved = [audit.SavedPeer(BytesIO(b"".join(json.dumps(row).encode()+b"\n" for row in p.log)))
                 for p in self.peers]
        self.assertEqual(audit.observe_fleet(saved, self.before), result)
        self.assertTrue(all(not s.stream.read() for s in saved))

    def test_carriage_search_is_bounded_and_does_not_infer_non_use(self):
        marker = b"\0" + bytes.fromhex(audit.CLASS) + bytes(76)
        budget = b"\1" + bytes.fromhex(audit.CLASS) + struct.pack("<Q", 19)
        data = b"\x16\0" + b"".join(prefix + struct.pack("<Q", daa)
                                  for prefix in [marker, budget] for daa in [32505, 32506, 32799, 32800])
        with patch.object(audit, "PARENT_SHA", audit.sha256(data).hexdigest()):
            report = audit.retained_markers(data)
        self.assertEqual((report["attemptPatterns"], report["budgetModelPatterns"]), (2, 2))
        self.assertFalse(report["nativeRowsDecoded"] or report["lifetimeNonUseConfirmed"])

    def test_opening_at_the_same_daa_cannot_replace_the_pinned_decision(self):
        for _, snapshot in self.before:
            snapshot["opening"][0]["block"] = self.peers[0].path[1]
        with self.assertRaisesRegex(ValueError, "decision"):
            self.check()

    def test_wrong_parent_root_or_omitted_claim_is_rejected(self):
        p = self.peers[0]
        p.tables[p.path[2]]["rows"] = []
        with self.assertRaisesRegex(ValueError, "collection mismatch"):
            self.check()

    def test_missing_last_post_state_is_rejected(self):
        p = self.peers[0]
        p.tables[p.path[3]]["available"] = False
        with self.assertRaisesRegex(ValueError, "parent state"):
            self.check()

    def test_missing_same_daa_transition_is_rejected(self):
        self.peers[0].path.pop(1)
        with self.assertRaisesRegex(ValueError, "broken edge"):
            self.check()

    def test_disagreement_on_red_membership_is_rejected(self):
        p = self.peers[-1]
        p.blocks[p.path[1]]["verboseData"]["mergeSetRedsHashes"] = []
        with self.assertRaisesRegex(ValueError, "different selected"):
            self.check()

    def test_repeated_carrier_and_changed_import_are_rejected(self):
        p = self.peers[0]
        p.blocks[p.path[2]]["verboseData"]["mergeSetRedsHashes"] = p.blocks[p.path[1]]["verboseData"]["mergeSetRedsHashes"]
        with self.assertRaisesRegex(ValueError, "reused merge"):
            self.check()
        p.pin["importEpoch"] += 1
        with self.assertRaisesRegex(ValueError, "changed peer"):
            self.check()

    def test_unknown_row_and_variable_free_prompt(self):
        for data in (b"", b"\x02", b"\1", b"\0"+bytes(148)+b"\2", b"\0"+bytes(149)):
            with self.assertRaises(ValueError):
                audit._claim(data)
        prefix = b"\1"+struct.pack("<III", 2, 1, 0)+bytes.fromhex(audit.CLASS)+bytes(68)
        out = audit._claim(prefix+struct.pack("<QQBQQ", 1, 32506, 1, 32510, 131798)+bytes(64))
        self.assertEqual((out["model"], out["daa"], out["blue"]), (audit.CLASS, 32506, 131798))
        with self.assertRaisesRegex(ValueError, "wrong public parent"):
            audit.retained_markers(prefix)
