import copy
import json
import unittest
from unittest.mock import Mock, patch

import t13_resident_latency as w


def h(n):
    return f"{n:0128x}"


NS = 1_000_000_000
PIN = dict(peer="observer1", genesis=h(700), params="4"*64, schedule="5"*64, importEpoch=8)


def plan():
    return dict(pin=PIN.copy(), run="one", clockDomain="boot-A", limitsId="same-host", clock="public",
                rule="resident", leaseVersion=3, activity="normal", startup="cold", requests=[
                    dict(id="one", startNs=0, readyNs=9*NS, requestedNs=6*NS,
                         lease=h(101), sequence=5, job=h(102), model=h(103), offer=h(104)),
                    dict(id="two", startNs=0, requestedNs=8*NS, model=h(103), reason="funding_unavailable")])


def point(n):
    return dict(block=h(n), blue=str(10*n), daa=str(n//2))


def edge(n, parent=None):
    return dict(block=h(n), parent=h(parent or n-1), blue=10*n, daa=n//2)


def frame(n, seconds):
    def view(kind, state):
        return dict(kind=kind, state=state, found=True, version=1, readOnly=True,
                    genesis=PIN["genesis"], consensusParamsId=PIN["params"], consensusScheduleId=PIN["schedule"],
                    selectedBlock=h(n), selectedBlue=str(n*10), selectedDaa=str(n//2), importEpoch="8",
                    nativePostStateRoot=h(999))
    lease = dict(id=h(101), profile=h(111), originMs="1000000", cycleMs="600000", leaseVersion=3)
    phase = dict(kind="queued") if n < 3 else dict(kind="exec-bound", close=h(3), reservation=h(105), slot="0")
    offer = dict(id=h(104), version=2, minimalReview=True, lease=h(101), sequence="5", profile=h(111),
                 job=h(102), model=h(103), accepted=point(2), acceptedClockMs="3950000", phase=phase, rewardReservation=h(121))
    cert = dict(purposeIndex=0, accepted=point(4), close=h(3), round=h(122), freeze=h(123))
    panel = dict(purposeIndex=1, accepted=point(6), round=h(124), freeze=h(125))
    cycle = dict(lease=lease, sequence="5", cycleStartMs="4000000", intakeCutMs="3970000", offersComplete=True, offers=[offer], preparation=dict(version=3),
                 queue=dict(offers=[h(104)]), ready=dict(id=h(126), accepted=dict(point(1), clockMs="3300000"), rounds=[dict(round=h(122)), dict(round=h(124))]),
                 exec=dict(accepted=point(3), round=h(122), ready=h(126), freeze=h(123),
                           slots=[dict(slot="0", offer=h(104), claim=h(130) if n >= 5 else None)]) if n >= 3 else None,
                 certificates=[cert, panel] if n >= 6 else [cert] if n >= 4 else [])
    rand = dict(candidateSet=h(132), role="G14", accepted=point(6), certificate=h(6), commitment=h(125), round=h(124))
    review = dict(role="G14", randomness=rand if n >= 6 else None, acceptedReplayRowPresent=n >= 7,
                  allocation=dict(id=h(133), randomness=rand), selectedReviewer=dict(operator=h(160)))
    claim = dict(claim=h(130), lease=lease, offer=offer, candidateSet=dict(id=h(132)),
                 original=dict(executionAnchor=h(3), work=h(131), block=h(5), execSlot="0",
                               reservation=h(105), minerOperator=h(150)), reviews=[review],
                 dualApproval=dict(work=h(131), accepted=point(7), allocations=[h(133)], operators=[h(150), h(160)]) if n >= 7 else None,
                 nativeFinal=dict(block=h(8), claim=h(130), work=h(131)) if n >= 8 else None)
    return dict(pin=PIN.copy(), run="one", clockDomain="boot-A", monotonicNs=seconds*NS, edges=[edge(n)],
                cohort={k: plan()[k] for k in w.COHORT},
                cycles=[dict(lease=h(101), sequence=5, view=view(w.CYCLE, cycle))],
                claims={h(130): view(w.CLAIM, claim)} if n >= 5 else {},
                metrics=dict(processMetrics=dict(cpuUsage=n/10, residentSetSize=1024),
                             bandwidthMetrics=dict(p2pBytesRx=100*n, p2pBytesTx=10*n),
                             storageMetrics=dict(storageSizeBytes=500*n)))


def series():
    return [frame(n, t) for n, t in enumerate((10, 20, 40, 60, 121, 200, 911), 2)]


class ResidentLatency(unittest.TestCase):
    def test_missing_requests_and_targets_are_not_expiry(self):
        result = w.report(plan(), series())
        self.assertEqual(result["counts"], dict(unaccepted=1, expired=0, incomplete=0, final=1))
        self.assertEqual(result["reasons"], {"funding_unavailable": 1})
        self.assertEqual(result["rows"][0]["seconds"], dict(startup=9, admission=4, exec=30, panel=61, final=901))
        self.assertEqual(result["seconds"]["panel"]["aboveUpper"], 1)
        self.assertEqual(result["seconds"]["exec"]["missing"], 1)
        self.assertEqual(result["rows"][0]["selectedProgress"]["exec"], dict(edges=2, blue=20, daa=1))
        self.assertEqual(result["resources"]["p2pBytesRx"]["delta"], 600)
        self.assertIsNone(result["settlement"])
        self.assertEqual(w.stats(list(range(1, 21))), dict(count=20, median=10.5, p95=19, maximum=20))

    def test_native_expiry_separate_from_waiting(self):
        snapshots = series()[:2]
        self.assertEqual(w.report(plan(), snapshots)["counts"]["incomplete"], 1)
        snapshots[1]["cycles"][0]["view"]["state"]["offers"][0]["phase"] = dict(kind="unexecuted", block=h(3))
        self.assertEqual(w.report(plan(), snapshots)["counts"]["expired"], 1)

    def test_rollback_removes_final_and_reacceptance_is_retimed(self):
        rows = series() + [frame(7, 930)]
        result = w.report(plan(), rows)
        self.assertEqual(result["withdrawals"], [dict(request="one", stage="final", block=h(8), atNs=930*NS)])
        self.assertEqual(result["seconds"]["final"]["count"], 0)
        self.assertEqual(w.report(plan(), rows+[frame(8, 960)])["seconds"]["final"]["maximum"], 950)

    def test_backfilled_tip_has_no_fabricated_clock(self):
        rows = series()
        rows.pop(2)
        rows[2]["edges"].insert(0, edge(4))
        result = w.report(plan(), rows)
        self.assertEqual(result["rows"][0]["absentTipSamples"], ["exec"])
        self.assertEqual(result["seconds"]["exec"]["count"], 0)
        self.assertEqual(result["seconds"]["panel"]["count"], 1)

    def test_reject_wrong_clock_branch_or_subject(self):
        for change in (
            lambda f: f.update(run="two"), lambda f: f.update(clockDomain="other"),
            lambda f: f["pin"].update(peer="B"), lambda f: f.update(monotonicNs=1),
            lambda f: f["edges"][0].update(parent=h(700)),
            lambda f: f["claims"][h(130)].update(nativePostStateRoot=h(6)),
            lambda f: f["claims"][h(130)]["state"]["nativeFinal"].update(claim=h(7)),
            lambda f: f["claims"][h(130)]["state"]["reviews"][0].update(acceptedReplayRowPresent=False),
            lambda f: f["cycles"][0]["view"]["state"]["certificates"][1].update(round=h(3)),
            lambda f: f["cycles"][0]["view"]["state"]["offers"][0].update(sequence="4"),
        ):
            rows = series()
            change(rows[-1])
            with self.assertRaises(ValueError):
                w.report(plan(), rows)
        p = plan()
        p["requests"].append(copy.deepcopy(p["requests"][0]))
        with self.assertRaises(ValueError):
            w.report(p, series())

    def test_only_a_moving_sink_can_retry(self):
        rpc = Mock()
        rpc.call.side_effect = [dict(sink=h(i)) for i in (1, 2, 2, 3, 3)]
        with patch.object(w, "identity", return_value=PIN), patch.object(
                w, "capture", side_effect=[ValueError("moved"), {}, ValueError("invalid")]):
            self.assertEqual(w.stable_sample(rpc, plan(), {})["retries"], 1)
            with self.assertRaisesRegex(ValueError, "invalid"):
                w.stable_sample(rpc, plan(), {})

    def test_lease_version_does_not_follow_job_wire_or_cycle_plan(self):
        records = series()
        r = w.report(plan(), records)["rows"][0]["receipts"]
        self.assertEqual((r["leaseVersion"], r["jobWireVersion"], r["intakeCutMs"]), (3, 2, 3970000))
        for frame in records:
            frame["cohort"].update(leaseVersion=2, rule="independent")
            cycle = frame["cycles"][0]["view"]["state"]
            cycle.update(intakeCutMs="3940000")
            cycle["lease"]["leaseVersion"] = 2
            cycle["offers"][0]["acceptedClockMs"] = "3939999"
        earlier = dict(plan(), leaseVersion=2, rule="independent")
        self.assertEqual(w.report(earlier, records)["rows"][0]["receipts"]["leaseVersion"], 2)
        records[0]["cycles"][0]["view"]["state"]["offers"][0]["acceptedClockMs"] = "3940000"
        with self.assertRaisesRegex(ValueError, "half-open"):
            w.report(earlier, records)

    def test_missing_and_mixed_versions_or_wrong_cut_are_rejected(self):
        for mutate in (lambda c: c["lease"].pop("leaseVersion"),
                       lambda c: c["lease"].update(leaseVersion=2),
                       lambda c: c.pop("intakeCutMs"),
                       lambda c: c.update(intakeCutMs="3940000"),
                       lambda c: c["offers"][0].update(version=3),
                       lambda c: c["offers"][0].update(acceptedClockMs="3970000"),
                       lambda c: c["ready"]["accepted"].update(blue="20")):
            rows = series()
            mutate(rows[0]["cycles"][0]["view"]["state"])
            with self.assertRaises(ValueError):
                w.report(plan(), rows)

    def test_comparison_never_combines_cohorts(self):
        new = w.report(plan(), series())
        old = copy.deepcopy(new)
        old["run"], old["cohort"]["rule"] = "earlier", "legacy"
        with self.assertRaises(ValueError):
            w.compare(old, new)
        old["cohort"]["leaseVersion"] = 2
        self.assertEqual(w.compare(old, new)["candidate"]["requests"], 2)
        for key in ("limitsId", "clock", "startup", "activity"):
            changed = copy.deepcopy(old)
            changed["cohort"][key] = "different"
            with self.assertRaises(ValueError):
                w.compare(changed, new)

    def test_capture_uses_pinned_native_rpc(self):
        sample = series()[-1]
        def call(method, args=None):
            if method == "getMetrics":
                return sample["metrics"]
            if method == "getBlockDagInfo":
                return dict(sink=h(8))
            self.assertEqual(method, "getPalwFenceSchedule")
            view = sample["cycles"][0]["view"] if args["view"] == w.CYCLE else sample["claims"][h(130)]
            return dict(found=True, available=True, nowDaa=4, viewJson=json.dumps(view))
        with patch.object(w, "identity", return_value=PIN), patch.object(w, "selected", return_value=edge(8)), \
             patch.object(w.time, "monotonic_ns", return_value=911*NS):
            self.assertEqual(w.capture(Mock(call=call), plan(), {h(7): None}), sample)
            before_signing = dict(plan(), requests=[], observeCycles=[dict(lease=h(101), sequence=5)])
            self.assertEqual(w.capture(Mock(call=call), before_signing, {h(7): None}), sample)
            with self.assertRaises(ValueError):
                w.report(before_signing, [sample])


if __name__ == "__main__":
    unittest.main()
