import copy
import json
import tempfile
import unittest
from pathlib import Path

import t13_initial_four as observer
from test_t13_resident_latency import as_direct, h, initial_run


def trace(i):
    plan, frames = initial_run()
    plan["pin"]["peer"] = f"observer-{i}"
    plan["clockDomain"] = f"clock-{i}"
    plan["pin"]["importEpoch"] += i
    for frame in frames:
        frame.update(pin=plan["pin"], clockDomain=plan["clockDomain"])
        frame["monotonicNs"] += i * 100
        for doc in [e["view"] for e in frame["cycles"]] + list(frame["claims"].values()):
            doc["importEpoch"] = str(plan["pin"]["importEpoch"])
        if not frame["cycles"]:
            continue
        cycle = frame["cycles"][0]["view"]["state"]
        cycle["lease"].update(operationalKeys=[h(j) for j in range(200, 204)], roleAssignment=h(300),
                              firstSequence="4", endSequenceExclusive="10")
        if cycle["exec"]:
            cycle["exec"]["clockMs"] = "3999999"
        offer = cycle["offers"][0]
        offer.update(originalFeeReleased=False, originalFeePaid=h(400) if frame["claims"] else None,
                     reservedRewardSompi="1")
        offer["class"] = h(405)
        for cert in cycle["certificates"]:
            purpose = cert["purposeIndex"]
            cert["releaseRoot"] = h(410 + purpose)
            cert["parent"] = h(55 if purpose else 3)
            cert["accepted"]["clockMs"] = "4240000" if purpose else "4000000"
            if purpose:
                cert["close"] = h(55)
        if frame["edges"][0]["block"] == h(6):
            frame["edges"][0]["parent"] = h(55)
            frame["edges"].insert(0, dict(block=h(55), blue=55, daa=2, parent=h(5)))
        if frame["claims"]:
            claim = frame["claims"][h(130)]["state"]
            claim.update(ownerWorkAdmissionPending=False, workFaultId=None, failedReview=None)
            claim["original"].update(model=h(405), accepted=dict(block=h(5), blue="50", daa="2"))
            claim["candidateSet"].update(count=4, frozenAt=claim["original"]["accepted"].copy())
            if claim["dualApproval"]:
                claim["dualApproval"].update(id=h(415), approvalIds=[h(416)])
            if claim["nativeFinal"]:
                claim["nativeFinal"]["id"] = h(417)
    for f in frames:
        for edge in f["edges"]:
            edge.update(palwCommitment=h(600), utxoCommitment=h(610))
    return plan, frames


def fleet():
    return [trace(i) for i in range(4)]


class InitialFour(unittest.TestCase):
    def test_four_direct_start_receipts_and_no_cohort_mixing(self):
        inputs = [as_direct(*pair) for pair in fleet()]
        result = observer.compare(h(104), inputs)
        self.assertEqual(result["common"]["directStart"], h(90))
        self.assertNotIn("recovery", result["common"])
        self.assertEqual(result["common"]["final"], h(8))
        self.assertTrue(result["nativeFinalObserved"])
        self.assertIsNone(result["unattended"])
        self.assertIsNone(result["settlement"])
        with self.assertRaises(ValueError):
            observer.compare(h(104), inputs[:3]+[trace(3)])

    def test_distinct_clocks_and_import_epochs_with_common_selected_receipts(self):
        result = observer.compare(h(104), fleet())
        self.assertEqual(result["common"]["certificateOffsetsMs"], [0, 240000])
        self.assertEqual(result["common"]["final"], h(8))
        self.assertTrue(result["nativeFinalObserved"])
        self.assertIsNone(result["settlement"])
        self.assertEqual(len({o["observedNs"]["recovery"] for o in result["observers"]}), 4)

    def test_rollback_or_backfill_never_counts_a_withdrawn_final_or_estimates_a_time(self):
        inputs = fleet()
        for _, frames in inputs:
            frames[1]["edges"].insert(0, frames.pop(0)["edges"][0])
            previous = copy.deepcopy(frames[-2])
            previous["monotonicNs"] = frames[-1]["monotonicNs"] + 100
            frames.append(previous)
        result = observer.compare(h(104), inputs)
        self.assertFalse(result["nativeFinalObserved"])
        self.assertIsNone(result["observers"][0]["seconds"]["recoveryToLease"])
        self.assertEqual(result["observers"][1]["withdrawals"][0]["stage"], "final")

    def test_unique_nodes_and_common_tip_required(self):
        for inputs in [fleet()[:3], fleet() + [trace(4)], [trace(0)] * 4]:
            with self.assertRaises(ValueError):
                observer.compare(h(104), inputs)
        for case in ("root", "tip", "run", "commitment", "branch"):
            with self.subTest(case=case), self.assertRaisesRegex(ValueError, "different run"):
                inputs = fleet()
                plan, frames = inputs[-1]
                latest = frames[-1]
                if case == "root":
                    for doc in (latest["cycles"][0]["view"], latest["claims"][h(130)]):
                        doc["nativePostStateRoot"] = h(9999)
                elif case == "branch":
                    frames[2]["edges"][0]["utxoCommitment"] = h(800)
                elif case == "tip":
                    frames.pop()
                elif case == "run":
                    plan["run"] = "other"
                    for frame in frames:
                        frame["run"] = "other"
                else:
                    latest["cycles"][0]["view"]["state"]["certificates"][0]["releaseRoot"] = h(900)
                observer.compare(h(104), inputs)

    def test_four_matching_invalid_observations_are_rejected(self):
        for case in ("fee", "seat", "before", "late", "freeze", "score", "queue", "fault", "producer", "parent"):
            with self.subTest(case=case), self.assertRaises(ValueError):
                inputs = fleet()
                for _, frames in inputs:
                    cycle = frames[-1]["cycles"][0]["view"]["state"]
                    claim = frames[-1]["claims"][h(130)]["state"]
                    if case == "fee":
                        claim["offer"]["originalFeePaid"] = None
                    elif case == "seat":
                        cycle["lease"]["operationalKeys"][1] = h(200)
                    elif case == "before":
                        cycle["certificates"][1]["accepted"]["clockMs"] = "4239999"
                    elif case == "late":
                        cycle["certificates"][0]["accepted"]["clockMs"] = "4030001"
                    elif case == "freeze":
                        cycle["certificates"][1]["close"] = h(5)
                    elif case == "score":
                        cycle["certificates"][1]["accepted"]["daa"] = "4"
                    elif case == "parent":
                        cycle["certificates"][0]["parent"] = h(999)
                    elif case == "queue":
                        cycle["queue"]["offers"].append(h(900))
                    elif case == "fault":
                        claim["workFaultId"] = h(900)
                    else:
                        claim["dualApproval"]["operators"][0] = h(900)
                observer.compare(h(104), inputs)

    def test_stream_files_without_final(self):
        with tempfile.TemporaryDirectory() as home:
            paths = []
            for i, (plan, frames) in enumerate(fleet()):
                p, f = Path(home, f"{i}.json"), Path(home, f"{i}.jsonl")
                p.write_text(json.dumps(plan))
                f.write_text("".join(json.dumps(frame) + "\n" for frame in frames[:-2]))
                paths.append((p, f))
            result = observer.compare(h(104), observer.sources(paths))
            self.assertTrue(result["fourPeerAgreement"])
            self.assertFalse(result["nativeFinalObserved"])
