"""Synthetic, header-bound parent rows for the old selected RC3 interval."""
from copy import deepcopy
from contextlib import contextmanager, redirect_stderr, redirect_stdout
from io import BytesIO, StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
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
        self.history = f
        self.peers = [deepcopy(p) for _ in self.before]
        for peer, (pin, _) in zip(self.peers, self.before):
            peer.pin = deepcopy(pin)

    def check(self):
        return audit._replay(self.peers, self.before)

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
        saved = [BytesIO(b"".join(json.dumps(row).encode()+b"\n" for row in p.log)) for p in self.peers]
        replay = audit.replay_fleet(saved, self.before)
        count = replay.pop("savedReplyCount")
        self.assertEqual(count, sum(len(p.log) for p in self.peers))
        self.assertLessEqual(count, result["savedReplyUpperBound"])
        self.assertEqual(replay, result)
        self.assertTrue(all(not s.read() for s in saved))

    def native(self):
        anchor = self.before[0][1]["point"]
        pin = dict(audit.RC3, **{k: anchor[k] for k in ("block", "parent", "daa", "blue", "utxoCommitment")},
                   vestingStateRoot="ab"*64, parentStateRoot=anchor["palwCommitment"])
        p = self.peers[0]
        accepted = p.path[1]
        carrier = p.blocks[accepted]["verboseData"]["mergeSetBluesHashes"][1]
        event = dict(claim=self.cid, **{"class": audit.CLASS}, acceptedBlock=accepted, carryingBlock=carrier,
                     daa=32506, blue=131800, epoch=19, dedicatedDebit=False, reservedBlockUnits=1000000,
                     reservedRewardSompi=1234)
        target = dict(model=audit.CLASS, counts=dict(attempts=1, mergedAttempts=1, riders=3, earliestAttempt=event))
        report = dict(pin, scope="selected_lead_history_only", activationAllowed=False, ledgerWrites=False,
                      firstDaa=32080, priorBlock="98"*64, priorDaa=32079, checkedBlocks=1200,
                      models=[target], historyDigest="97"*64, unattributedAttempts=2,
                      unattributed=dict(missingBudget=1, attempts=1, riders=0))
        del report["parent"], report["parentStateRoot"]
        return pin, report

    def test_native_only_requires_no_calls_and_keeps_unknowns(self):
        pin, native = self.native()
        out = audit.compare_native(self.before, pin, native)
        self.assertTrue(out["coversEpoch19ByDaa"])
        self.assertEqual(out["unattributed"], dict(missingBudget=1, attempts=1, riders=0))
        self.assertEqual(out["publicRequestsRequired"], 0)
        self.assertFalse(any(p.log for p in self.peers))
        self.assertFalse(out["countsAdditive"] or out["migrationAuthorized"] or out["lifetimeNonUseConfirmed"])
        limited = dict(native, firstDaa=32506, priorDaa=32505, models=[])
        out = audit.compare_native(self.before, pin, limited)
        self.assertFalse(out["coversEpoch19ByDaa"] or out["lifetimeNonUseConfirmed"])
        self.assertIsNone(out["targetCounts"])

    def exec_report(self):
        pin, report = self.native()
        event = dict(block="35"*64, daa=32560, blue=131801, reservation="36"*64, fundingTransaction="39"*64,
                     fundingIndex=2, origin="moe2ExecBound", acceptedDaa=32506, expiresAt=32560,
                     oldRewardSompi=97, newRewardSompi=0)
        counts = dict(reservations=0, offers=0, handoffs=0, updates=3, deletions=1, rewardReductions=1,
                      windowReleases=1, closes=1, consumptions=0, earliestWrite=event)
        report["execBudget"] = dict(checkedBlocks=report["checkedBlocks"], writes=4,
                                    owners=[dict(model=audit.CLASS, counts=counts)])
        return pin, report

    def test_exec_release_only_and_unknown_bootstrap_are_distinct_from_missing_or_empty(self):
        pin, native = self.exec_report()
        def inspect():
            out = audit.compare_native(self.before, pin, native)
            self.assertFalse(out["lifetimeNonUseConfirmed"] or out["migrationAuthorized"] or out["signingAuthorized"])
            return out["execBudget"]

        native["models"] = []
        budget = native["execBudget"]
        self.assertEqual(inspect()["status"], "targetWriteObserved")
        self.assertEqual(inspect()["target"]["rewardReductions"], 1)
        budget["owners"][0]["model"] = None
        self.assertEqual(inspect()["status"], "unattributedWrites")
        self.assertEqual(inspect()["unattributed"]["windowReleases"], 1)
        budget["owners"][0]["model"] = "42"*64
        self.assertEqual(inspect()["status"], "noTargetWriteInInterval")
        budget.update(owners=[], writes=0)
        self.assertEqual(inspect()["status"], "noTargetWriteInInterval")
        del native["execBudget"]
        self.assertEqual(inspect()["status"], "missingJournal")

    def test_exec_insertions_preserve_earlier_offer_clock_only_on_handoff(self):
        pin, report = self.exec_report()
        budget = report["execBudget"]
        counts = budget["owners"][0]["counts"]
        budget["writes"] += 1
        event = counts["earliestWrite"]
        event.update(oldRewardSompi=None, newRewardSompi=97, daa=32507, origin="fastExecBound")
        counts["handoffs"] = 1
        out = audit.compare_native(self.before, pin, report)
        self.assertEqual(out["execBudget"]["target"]["handoffs"], 1)
        event.update(origin="moe2ExecBound")
        counts.update(handoffs=0, reservations=1)
        with self.assertRaisesRegex(ValueError, "invalid EXEC insertion"):
            audit.compare_native(self.before, pin, report)
        event.update(daa=32506)
        self.assertEqual(audit.compare_native(self.before, pin, report)["execBudget"]["target"]["reservations"], 1)

    def test_exec_history_requires_full_coverage_distinct_owners_and_consistent_writes(self):
        for scope, change in [
            ("budget", dict(checkedBlocks=1199)), ("budget", dict(writes=5)), ("budget", dict(owners=[])),
            ("counts", dict(rewardReductions=0)), ("counts", dict(windowReleases=5)),
            ("counts", dict(closes=True)), ("counts", dict(consumptions=4)),
            ("event", dict(daa=32079)), ("event", dict(acceptedDaa=32561)), ("event", dict(block="98"*64)),
            ("event", dict(origin="attempt")), ("event", dict(oldRewardSompi=None)), ("event", dict(newRewardSompi=False)),
        ]:
            pin, report = self.exec_report()
            budget = report["execBudget"]
            counts = budget["owners"][0]["counts"]
            {"budget": budget, "counts": counts, "event": counts["earliestWrite"]}[scope].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                audit.compare_native(self.before, pin, report)
        pin, report = self.exec_report()
        report["execBudget"]["owners"] *= 2
        report["execBudget"]["writes"] *= 2
        with self.assertRaisesRegex(ValueError, "duplicate EXEC"):
            audit.compare_native(self.before, pin, report)

    def test_matching_native_merged_attempt_is_one_admission_riders_are_separate(self):
        pin, native = self.native()
        replay = self.check()
        out = audit.compare_native(self.before, pin, native, replay)
        self.assertEqual(out["earliestComparisons"][0]["match"], "sameAdmission")
        self.assertEqual(out["targetCounts"]["attempts"], 1)
        self.assertEqual(out["targetCounts"]["riders"], 3)
        self.assertFalse(out["countsAdditive"])
        native["models"][0]["model"] = "8a"*64
        out = audit.compare_native(self.before, pin, native, replay)
        self.assertIsNone(out["targetCounts"])
        self.assertEqual(out["earliestComparisons"][0]["budgetModel"], "8a"*64)
        self.assertEqual(out["earliestComparisons"][0]["match"], "sameAdmission")
        native["models"][0]["model"] = audit.CLASS
        native["models"][0]["counts"]["earliestAttempt"]["class"] = "8a"*64
        out = audit.compare_native(self.before, pin, native, replay)
        self.assertEqual(out["earliestComparisons"][0]["match"], "differentClaimClass")

    def test_same_daa_before_decision_and_later_branch_are_not_joined(self):
        pin, native = self.native()
        replay = self.check()
        event = native["models"][0]["counts"]["earliestAttempt"]
        event.update(blue=131797, acceptedBlock="cc"*64)
        out = audit.compare_native(self.before, pin, native, replay)
        self.assertEqual(out["earliestComparisons"][0]["match"], "outsideOpeningWindow")
        pin["block"] = native["block"] = "aa"*64
        out = audit.compare_native(self.before, pin, native, replay)
        self.assertFalse(out["sharedCensusAnchor"])
        self.assertEqual(out["earliestComparisons"][0]["match"], "noSharedReplay")

    def test_baseline_claim_does_not_count_as_opening_admission(self):
        p = Peer()
        parent = p.add("01"*64, 32506, 131797)
        value = (b"\0" + bytes.fromhex(audit.CLASS) + bytes(68) +
                 struct.pack("<QQBQ", 1, 32506, 0, 131797) + bytes.fromhex(parent))
        first = p.add(parent, 32506, 131798, rows={self.cid: value})
        end = p.add(first, 32800, 131799, rows={self.cid: value})
        p.path = [first, end]
        window, rows = audit._window(p, dict(block=first, daa=32506, blue=131798),
                                      dict(block=end, blue=131799), True)
        self.assertTrue(window["openingParentSameDaa"])
        self.assertIn(self.cid, rows["preOpeningClaims"])
        self.assertEqual(rows["targetClaims"], {})

    def test_native_ambiguous_or_changed_data_fails_closed(self):
        replay = self.check()
        for field in ("anchor", "epoch", "dedicated", "carrier", "prior", "unknown"):
            pin, native = self.native()
            event = native["models"][0]["counts"]["earliestAttempt"]
            if field == "anchor":
                pin["parentStateRoot"] = "ac"*64
            elif field == "epoch":
                event["epoch"] = 20
            elif field == "dedicated":
                event.update(epoch=None, dedicatedDebit=True)
            elif field == "carrier":
                event["carryingBlock"] = "de"*64
            elif field == "prior":
                native["priorDaa"] = 32080
            else:
                native["unattributedAttempts"] = 0
            with self.subTest(field=field), self.assertRaises(ValueError):
                audit.compare_native(self.before, pin, native, replay)

    def test_zero_assigned_attempts_preserve_unknowns_and_riders(self):
        pin, report = self.native()
        report.update(models=[], unattributedAttempts=0, unattributed=dict(missingBudget=0, attempts=0, riders=0))
        out = audit.compare_native(self.before, pin, report)
        self.assertEqual((out["targetAttributedAttempts"], out["unattributedAttempts"]), (0, 0))
        with self.assertRaisesRegex(ValueError, "exceed stopped-DB history"):
            audit.compare_native(self.before, pin, report, self.check())
        self.assertFalse(out["lifetimeNonUseConfirmed"] or out["budgetReleasesKnown"])
        report.update(unattributedAttempts=3, unattributed=dict(missingBudget=1, attempts=1, riders=1),
                      models=[dict(model=audit.CLASS, counts=dict(attempts=0, mergedAttempts=0,
                                                               riders=2, earliestAttempt=None))])
        out = audit.compare_native(self.before, pin, report)
        self.assertEqual(out["targetCounts"]["riders"], 2)
        self.assertEqual(out["targetAttributedAttempts"], 0)
        self.assertEqual(out["unattributedAttempts"], 3)
        self.assertEqual(out["earliestComparisons"], [])

    def test_disappearing_claim_preserves_acceptance_without_inventing_a_budget_release(self):
        replay = self.check()
        pin, report = self.native()
        out = audit.compare_native(self.before, pin, report, replay)
        self.assertEqual(out["targetAttributedAttempts"], 1)
        self.assertEqual(out["earliestComparisons"][0]["firstAbsentAt"], self.peers[0].path[2])
        self.assertFalse(out["budgetReleasesKnown"] or replay["budgetReleasesKnown"])
        self.assertFalse(out["lifetimeNonUseConfirmed"])

    def evidence(self):
        import testnet12_offline_db_migration as db
        pin, report = self.exec_report()
        promoted = self.history.promoted()
        after = self.history.fleet(promoted)
        for key in ("block", "blue", "daa", "utxoCommitment"):
            pin[key] = report[key] = promoted["point"][key]
        pin["parent"] = promoted["point"]["parent"]
        pin["parentStateRoot"] = promoted["point"]["palwCommitment"]
        report.update(models=[], unattributedAttempts=0, unattributed=dict(missingBudget=0, attempts=0, riders=0))
        report["execBudget"].update(writes=0, owners=[])
        row = {k: dict(writes=0, earliest=None) for k in db._EXEC_EVENTS}
        row.update(model=audit.CLASS, repeatedArtifact=False, reservedWrites=0, unused=None)
        report["firstExecEvidence"] = dict(version=1, checkedBlocks=report["checkedBlocks"],
                                           unattributedActivityWrites=0, unattributedFirstLeadWrites=0,
                                           auxiliaryWrites=0, models=[row])
        return report, row, lambda: audit.exec_census_preview(self.before, after, pin, report)

    def test_partial_history_cannot_create_a_migration_mask(self):
        report, row, preview = self.evidence()
        for observed in (False, True):
            if observed:
                row.update(unused=False, activity=dict(writes=1, earliest=dict(block="42"*64, daa=32560,
                           blue=131801, index=0, details=dict(origin="attempt"))))
            result = preview()
            self.assertEqual(result["observedActivity"], [audit.CLASS] if observed else [])
            self.assertIsNone(result["unusedMask"])
            self.assertIsNone(result["census"])
            self.assertFalse(result["migrationAuthorized"] or result["lifetimeNonUseConfirmed"])

    def test_mixed_incomplete_or_ambiguous_events_rejected(self):
        for change in (lambda v, r: v.update(checkedBlocks=1), lambda v, r: v.update(version=True),
                       lambda v, r: v["models"].append(r), lambda v, r: r.update(unused=True),
                       lambda v, r: r.update(reservedWrites=False), lambda v, r: r["activity"].update(writes=1),
                       lambda v, r: r.update(registration=dict(writes=1, earliest=dict(block="42"*64, daa=1,
                                                    blue=1, index=0, details={})))):
            report, row, preview = self.evidence()
            change(report["firstExecEvidence"], row)
            with self.assertRaises(ValueError):
                preview()

    def test_history_evidence_cannot_disappear_in_archive_tail(self):
        import testnet12_offline_db_migration as db
        part, row, _ = self.evidence()
        row["reservedWrites"] = 1
        full = deepcopy(part)
        db._exec_extension(part, full)
        full["firstExecEvidence"]["models"][0]["reservedWrites"] = 0
        with self.assertRaises(ValueError):
            db._exec_extension(part, full)
        del full["firstExecEvidence"]
        with self.assertRaises(ValueError):
            db._exec_extension(part, full)

    def test_exec_census_matches_rust_and_excludes_released_jobs(self):
        self.assertEqual(audit._census_digest("11"*64, 33520, [(0, "22"*64), (1, "33"*64)], 2),
                         "d2affca366e06d1d3e6d6ebca7fac8f0524b7ef2541a08e073e8da1656cc9289b8d356aac6a3ef9ca2e6bb1c9fa5d2e9cc430b5af18201e0e1290c7056d15c36")
        pin, report = self.exec_report()
        promoted = self.history.promoted()
        after = self.history.fleet(promoted)
        for key in ("block", "blue", "daa", "utxoCommitment"):
            pin[key] = report[key] = promoted["point"][key]
        pin["parent"] = promoted["point"]["parent"]
        pin["parentStateRoot"] = promoted["point"]["palwCommitment"]
        report.update(models=[], unattributedAttempts=0, unattributed=dict(missingBudget=0, attempts=0, riders=0))
        preview = lambda: audit.exec_census_preview(self.before, after, pin, report)
        self.assertEqual(preview()["unusedMask"], 0)
        report["execBudget"]["owners"][0]["model"] = None
        with self.assertRaisesRegex(ValueError, "unattributed"):
            preview()
        report["execBudget"].update(writes=0, owners=[])
        self.assertEqual(preview()["unusedMask"], 1)
        self.assertFalse(preview()["migrationAuthorized"])
        report["models"] = self.native()[1]["models"]
        counts = report["models"][0]["counts"]
        self.assertEqual(counts["earliestAttempt"]["class"], audit.CLASS)
        for riders, attempts in ((1, 1), (0, 2)):
            counts.update(riders=riders, attempts=attempts)
            for mismatch in (None, 1, False, 3):
                if mismatch is None:
                    counts.pop("classMismatches", None)
                else:
                    counts["classMismatches"] = mismatch
                with self.assertRaises(ValueError):
                    preview()
            counts["classMismatches"] = 0
            self.assertEqual(preview()["unusedMask"], 0)
        counts.pop("classMismatches")
        counts.update(riders=0, attempts=1)
        self.assertEqual(preview()["unusedMask"], 0)
        report["models"] = []
        report["firstDaa"] = 32507
        with self.assertRaisesRegex(ValueError, "incomplete"):
            preview()

    @contextmanager
    def _four_archives(self):
        pin, report = self.exec_report()
        promoted = self.history.promoted()
        after = self.history.fleet(promoted)
        for i in range(4):
            self.before[i][0]["importEpoch"] = after[i][0]["importEpoch"] = i
        for key in ("block", "blue", "daa", "utxoCommitment"):
            pin[key] = report[key] = promoted["point"][key]
        pin.update(parent=promoted["point"]["parent"], parentStateRoot=promoted["point"]["palwCommitment"])
        report.update(models=[], unattributedAttempts=0, unattributed=dict(missingBudget=0, attempts=0, riders=0))
        report["execBudget"].update(writes=0, owners=[])
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            def write(path, value):
                path.write_bytes(json.dumps(value).encode())
                return audit.sha256(path.read_bytes()).hexdigest()
            def pack(i, manifest, corrupt=False):
                run = root / str(i)
                run.mkdir(exist_ok=True)
                # All four tips share the cutoff DAA, with one extra child per tip.
                tip = dict(pin, block=f"{i+16:02x}"*64, blue=pin["blue"]+1, parent=pin["block"],
                           parentStateRoot=pin["vestingStateRoot"])
                full = dict(report, block=tip["block"], blue=tip["blue"], historyDigest=f"{i+32:02x}"*64,
                            checkedBlocks=1201, execBudget=dict(report["execBudget"], checkedBlocks=1201),
                            commonPrefix=dict(pin=pin, history=deepcopy(report)))
                if corrupt:
                    full["commonPrefix"]["history"]["historyDigest"] = "ac"*64
                cfg = dict(pinSha256=write(run/"pin", tip), binarySha256=audit.sha256(binary.read_bytes()).hexdigest(),
                           profileSha256=audit.sha256(profile.read_bytes()).hexdigest(),
                           leadHistoryThroughBlock=pin["block"], backupManifestSha256=manifest,
                           minimumFreeBytes=12 << 30, backup=f"/archives/{i}", binary="/reader",
                           pin="/input/pin", profile="/input/rc3")
                receipt = dict(schema="misaka.selected-lead-history/v1", activationAllowed=False, ledgerWrites=False,
                               inputSha256=write(run/"input", cfg), sourceManifestSha256=manifest,
                               reportSha256=write(run/"lead-history.json", full))
                for k in ("pinSha256", "binarySha256", "profileSha256", "leadHistoryThroughBlock"):
                    receipt[k] = cfg[k]
                for k in ("scope", "firstDaa", "historyDigest", "checkedBlocks", "priorBlock", "priorDaa", "unattributedAttempts"):
                    receipt[k] = full[k]
                write(run/"receipt.json", receipt)
                write(run/"preserved.json", dict(manifestSha256=manifest, files=4, bytes=100,
                      namespace=dict(backupReadOnly=True, interfaces=["lo"], parent=dict(net="n1", mnt="m1"),
                                     child=dict(net="n2", mnt="m2"))))
                return ["--archive", str(i), str(run/"pin"), str(run/"lead-history.json"), str(run/"input")]

            profile, binary = root/"profile", root/"binary"
            write(profile, {})
            commit = "12"*20
            elf = bytearray(64)
            elf[:6] = b"\x7fELF\x02\x01"
            struct.pack_into("<H", elf, 18, 62)
            binary.write_bytes(elf + commit.encode())
            write(root/"before", dict(observations=self.before))
            write(root/"after", dict(observations=after))
            args = [str(root/"before"), "--after", str(root/"after"), "--reader", str(profile), str(binary), commit]
            for i in range(4):
                args.extend(pack(i, str(i+1)*64))
            yield root, args, pack

    def test_four_independent_stopped_tips_compare_one_common_prefix(self):
        with self._four_archives() as (root, args, pack):
            with redirect_stdout(StringIO()) as stream:
                audit.main(args)
            result = json.loads(stream.getvalue())
            self.assertNotIn("sourceBindingsMatched", result)
            self.assertNotIn("sourceBindingFields", result)
            self.assertTrue(all("importEpoch" not in row for row in result["sources"]))
            self.assertEqual([s["additionalBlocks"] for s in result["sources"]], [1]*4)
            self.assertEqual(result["commonCensus"]["unusedMask"], 1)
            self.assertFalse(result["migrationAuthorized"] or result["sourceIdentityVerified"])
            with self.assertRaisesRegex(ValueError, "one archive per"):
                audit.main(args[:-5]+args[-10:-5])
            pack(3, "2"*64)
            with self.assertRaisesRegex(ValueError, "repeated archive manifest"):
                audit.main(args)
            pack(3, "4"*64, corrupt=True)
            with self.assertRaisesRegex(ValueError, "inconsistent common history"):
                audit.main(args)
            (root/"3"/"failed.json").touch()
            with self.assertRaisesRegex(ValueError, "failed archive"):
                audit.main(args)

    def test_archive_bindings_match_original_generation_manifest_and_pin_by_peer(self):
        with self._four_archives() as (root, args, _), patch(
                "testnet12_tb1_rc3.PROFILE", audit.sha256(b"{}").hexdigest()):
            path = root/"sources.json"
            rows = [dict(peer=str(i), importEpoch=i, backupManifestSha256=str(i+1)*64,
                         pinSha256=audit.sha256((root/str(i)/"pin").read_bytes()).hexdigest())
                    for i in range(4)]
            path.write_text(json.dumps(dict(sources=rows[::-1])))
            checked = args + ["--sources", str(path)]
            with redirect_stdout(StringIO()) as stream:
                audit.main(checked)
            result = json.loads(stream.getvalue())
            self.assertIs(result["sourceBindingsMatched"], True)
            self.assertEqual(result["sourceBindingFields"], list(rows[0]))
            self.assertEqual([(r["peer"], r["importEpoch"]) for r in result["sources"]],
                             [(str(i), i) for i in range(4)])
            for k in ("sourceIdentityVerified", "lifetimeNonUseConfirmed", "migrationAuthorized",
                      "deploymentAuthorized", "signingAuthorized"):
                self.assertIs(result[k], False)

            with patch("testnet12_tb1_rc3.PROFILE", "f"*64), self.assertRaisesRegex(ValueError, "RC3 archive profile"):
                audit.main(checked)
            original = (root/"0"/"input").read_bytes()
            for key, value in (("pin", "/archives/0/pin"), ("binary", "relative"),
                               ("minimumFreeBytes", False), ("minimumNativeBytes", 0)):
                (root/"0"/"input").write_text(json.dumps({**json.loads(original), key: value}))
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, "archive paths|archive reserves"):
                    audit.main(checked)
            (root/"0"/"input").write_bytes(original)

            # Both complete runs have valid receipts and the same common prefix.
            swapped = checked.copy()
            i = swapped.index("--archive")+1
            swapped[i], swapped[i+5] = swapped[i+5], swapped[i]
            with self.assertRaisesRegex(ValueError, "source manifest"):
                audit.main(swapped)
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                audit.main(checked + ["--sources", str(path)])
            for field, value, error in (
                    ("peer", "1", "one source binding"), ("peer", "other", "one source binding"),
                    ("importEpoch", False, "importEpoch"), ("importEpoch", 1, "importEpoch"),
                    ("pinSha256", rows[1]["pinSha256"], "source pin"),
                    ("backupManifestSha256", rows[1]["backupManifestSha256"], "source manifest"),
                    ("extra", True, "source fields")):
                bad = [*rows[1:], dict(rows[0], **{field: value})]
                path.write_text(json.dumps(dict(sources=bad)))
                with self.subTest(field=field, value=value), self.assertRaisesRegex(ValueError, error):
                    audit.main(checked)
            for bad in (None, dict(sources=rows[:-1]), dict(sources=rows, extra=1)):
                path.write_text(json.dumps(bad))
                with self.assertRaises(ValueError):
                    audit.main(checked)
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                audit.main([args[0], "--sources", str(path)])

    def test_after_pin_checks_legacy_roll_and_does_not_join_a_different_anchor(self):
        pin, report = self.native()
        promoted = self.history.promoted()
        after = self.history.fleet(promoted)
        for key in ("block", "blue", "daa", "utxoCommitment"):
            pin[key] = report[key] = promoted["point"][key]
        pin["parent"] = promoted["point"]["parent"]
        pin["parentStateRoot"] = promoted["point"]["palwCommitment"]
        out = audit.compare_native(self.before, pin, report, self.check(), after=after)
        self.assertTrue(out["afterCensusMatched"])
        self.assertFalse(out["sharedCensusAnchor"] or out["selectedAncestryConfirmed"])
        self.assertEqual(out["earliestComparisons"][0]["match"], "noSharedReplay")
        for key in ("parent", "parentStateRoot"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "anchor"):
                audit.compare_native(self.before, dict(pin, **{key: "cc"*64}), report, after=after)
        after[-1][0]["importEpoch"] += 1
        with self.assertRaisesRegex(ValueError, "import"):
            audit.compare_native(self.before, pin, report, after=after)

    def test_saved_streams_keep_the_original_cli_contract_and_recheck_the_last_pin(self):
        self.check()
        with TemporaryDirectory() as tmp:
            census = Path(tmp) / "before.json"
            census.write_text(json.dumps(dict(observations=self.before)))
            paths = [Path(tmp) / str(i) for i in range(4)]
            for peer, path in zip(self.peers, paths):
                path.write_text("".join(json.dumps(r)+"\n" for r in peer.log))
            args = [str(p) for p in [census, *paths]]
            with redirect_stdout(StringIO()) as stream:
                audit.main(args)
            out = json.loads(stream.getvalue())
            self.assertEqual(out["model"], out["targetClaims"][self.cid]["model"])
            pin, report = self.native()
            p, r = Path(tmp) / "pin.json", Path(tmp) / "lead-history.json"
            p.write_text(json.dumps(pin))
            r.write_text(json.dumps(report))
            with redirect_stdout(StringIO()) as stream:
                audit.main([args[0], "--native", str(p), str(r), *args[1:]])
            combined = json.loads(stream.getvalue())
            self.assertEqual(combined["native"]["earliestComparisons"][0]["match"], "sameAdmission")
            self.assertFalse(combined["native"]["countsAdditive"])
            rows = self.peers[0].log
            rows[-2]["result"]["importSessionEpoch"] += 1
            paths[0].write_text("".join(json.dumps(r)+"\n" for r in rows))
            with self.assertRaisesRegex(ValueError, "changed peer"):
                audit.main(args)

    def test_stopped_execution_checks_the_exact_files_and_embedded_commit_without_running_them(self):
        pin, report = self.native()
        with TemporaryDirectory() as tmp:
            run = Path(tmp)
            def write(name, obj):
                path = run / name
                path.write_bytes(json.dumps(obj).encode())
                return path

            def sha(path):
                return audit.sha256(path.read_bytes()).hexdigest()

            census = write("before.json", dict(observations=self.before))
            pin_file = write("pin.json", pin)
            report_file = write("lead-history.json", report)
            commit = "1a"*20
            binary = run / "mock-image"
            elf = bytearray(64)
            elf[:6] = b"\x7fELF\x02\x01"
            struct.pack_into("<H", elf, 18, 62)
            binary.write_bytes(elf + commit.encode())
            profile = write("profile.json", {})
            cfg = dict(pinSha256=sha(pin_file), profileSha256=sha(profile), binarySha256=sha(binary),
                       backupManifestSha256="ab"*32, binary="/unused/tool", backup="/unused/archive",
                       profile="/unused/profile", pin="/unused/pin", minimumFreeBytes=12 << 30)
            inputs = write("input.json", cfg)
            receipt = dict(schema="misaka.selected-lead-history/v1", activationAllowed=False, ledgerWrites=False,
                           inputSha256=sha(inputs), pinSha256=sha(pin_file), binarySha256=sha(binary),
                           reportSha256=sha(report_file), profileSha256=sha(profile), sourceManifestSha256="ab"*32)
            for key in ("scope", "firstDaa", "historyDigest", "checkedBlocks", "priorBlock", "priorDaa", "unattributedAttempts"):
                receipt[key] = report[key]
            write("receipt.json", receipt)
            preserved = dict(manifestSha256="ab"*32, files=2, bytes=100,
                             namespace=dict(backupReadOnly=True, interfaces=["lo"],
                                            parent=dict(net="n1", mnt="m1"), child=dict(net="n2", mnt="m2")))
            write("preserved.json", preserved)
            args = [str(census), "--native", str(pin_file), str(report_file)]
            with redirect_stdout(StringIO()) as stream:
                audit.main(args)
            self.assertIsNone(json.loads(stream.getvalue())["execution"])
            args += ["--execution", str(inputs), str(profile), str(binary), commit]
            with redirect_stdout(StringIO()) as stream:
                audit.main(args)
            result = json.loads(stream.getvalue())
            self.assertEqual(result["execution"]["sourceCommit"], commit)
            self.assertFalse(result["migrationAuthorized"] or result["signingAuthorized"])
            self.assertFalse(any(p.log for p in self.peers))
            for wrong in ("aa"*20, commit[:10]):
                with self.subTest(commit=wrong), self.assertRaises(ValueError):
                    audit.main([*args[:-1], wrong])
            for key in ("reportSha256", "pinSha256", "profileSha256", "binarySha256", "inputSha256",
                        "sourceManifestSha256", "historyDigest", "checkedBlocks", "priorDaa"):
                write("receipt.json", dict(receipt, **{key: "cd"*32}))
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, "receipt"):
                    audit.main(args)
            write("receipt.json", receipt)
            write("preserved.json", dict(preserved, manifestSha256="fe"*32))
            with self.assertRaisesRegex(ValueError, "preservation"):
                audit.main(args)
            write("preserved.json", preserved)
            binary.write_bytes(binary.read_bytes()+b"changed")
            with self.assertRaisesRegex(ValueError, "image"):
                audit.main(args)
            write("failed.json", {})
            with self.assertRaisesRegex(ValueError, "failed archive"):
                audit.main(args)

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
        self.assertEqual((out["classId"], out["daa"], out["blue"]), (audit.CLASS, 32506, 131798))
        with self.assertRaisesRegex(ValueError, "wrong public parent"):
            audit.retained_markers(prefix)
