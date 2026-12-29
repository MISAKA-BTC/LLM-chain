"""Synthetic exports only. The integration operator supplies actual originals."""
import copy
import json
import tempfile
import unittest
from pathlib import Path

import t13_court_delivery as audit
from t13_market_measurements import digest


def h(i):
    return f"{i:0128x}"


def snapshot(c, plan, finished):
    rows = []
    for i, (kind, role) in enumerate([("container", "producer"), ("artifact", "review/0"),
                                      ("container", "review/1"), ("trace", "provider"),
                                      ("archive", "panel-provider"), ("original", "provider")]):
        used = 2 if finished and i == 1 else 1
        failed = int(i == 1)
        row = dict(index=i, job=f"material{i}", binding=f"{i + 1:064x}", links=["L"], to="receiver",
                   charged_attempts=used, remaining_attempts=2-used, repeated_attempts=used-1, unknown=0,
                   successful_calls=used-failed, failed_attempts=failed, reserved_bytes=str(9 * used),
                   first_ms=2, last_ms=8 if used == 2 else 2,
                   duty=dict(site="A" if i < 3 else "B", job=plan["deliveryJob"], role=role, kind=kind, offset=0),
                   reservation=dict(release_ms=1, end_ms=9, deadline_ms=10, tail_ms=1, canonical_bytes=8,
                                    framing_and_openings=1, attempts=2, wire_allowance_bytes="18"),
                   observed=[dict(layer="http1_stream", samples=used, failed=failed, above_plan=0, incomplete=0, forward_bytes=str(used),
                                  reverse_bytes="0", repeat_forward_bytes=str(used-1), repeat_reverse_bytes="0")])
        row["from"] = "sender"
        if i < 3:
            subject = None if i == 0 else dict(original=c["claim"], work_key=c["workKey"], roots=list(c["roots"]),
                                              counts=list(c["counts"]), allocation=h(i + 90))
            row["resident"] = dict(genesis=plan["genesis"], offer=c["offer"], child=plan["child"], span=1,
                                   lane=i-1 if i else 2**32-1, subject=subject, job=plan["deliveryJob"],
                                   binding=f"{i + 22:064x}", payment_confirmed=None)
        rows.append(row)
    charged = len(rows) + int(finished)
    return dict(inventory_blake2b_256=plan["inventory"], rows=rows, job=plan["deliveryJob"],
                at_unix_ms_by_site=dict(A=12 if finished else 4, B=12 if finished else 4), windows_closed=finished,
                unknown_attempts=0, incomplete_samples=0, above_plan=0, outside_transfer_window=False,
                availability_confirmed=False, payment_confirmed=None, retry_authorized=False, attempts_charged=charged,
                attempts_unused=2*len(rows)-charged, wire_allowance_bytes=str(18*len(rows)),
                charged_wire_allowance_bytes=str(charged*9))


def exports():
    p = dict(cases=2, witnessBytes=32, chunkBytes=8, minFeePerPart=3)
    c = dict(claim=h(20), job=h(21), workKey=h(22), offer=h(23), origin=h(24), close=h(25),
             registration=h(26), reservation=h(27), roots=[h(i) for i in range(30, 34)], counts=[1, 2, 3, 4],
             slot=1, accepted=4, deadline=14, hardUntil=13, materialUntil=14, liabilityUntil=16, split=p, courtV3=False,
             jobTokens=10, evidenceBytes=640, sourceBodyBytes=5000, maxPositionTiles=1)
    pub = {k: h(i+1) for i, k in enumerate(audit.ROOTS)}
    pub.update(generation=1, profileFault=False)
    plan = dict(profile=pub["profile"], genesis=pub["genesis"], claim=c["claim"], offer=c["offer"], job=c["job"],
                child=h(70), providerTip=h(41), providerRead="served", pruningStart=h(38), checkpoint=h(39),
                inventory="c"*64, deliveryJob=h(63)+"/1",
                bounds=dict(latestFilingDaa=10, split=p.copy(), **{k: c[k] for k in audit.LIMITS}))
    docs = dict(plan=plan, interrupted=snapshot(c, plan, False), resumed=snapshot(c, plan, True))
    closed = copy.deepcopy(docs["resumed"])
    for row in closed["rows"]:
        del row["reservation"]
    axes = [dict(layer="http1_stream", axis={kind: name}, bytes=str(n), repeat_bytes=str(int(n > 0)),
                 observed_interval_bps=str(n * 800)) for kind, name, n in
            (("link", "L", 7), ("out", "sender", 7), ("in", "receiver", 7), ("out", "receiver", 0), ("in", "sender", 0))]
    closed.update(axes=[dict(**axis, period=dict(start_ms=0, end_ms=10, stopped_ms=int(i == 0), lost_units=1,
                                               attempted_units=7, layer="http1_stream", axis=axis["axis"])) for i, axis in enumerate(axes)],
                  physical_axes=[dict(**axis, start_ms=0, end_ms=10) for axis in axes], incomplete=False, missing_periods=0)
    docs["collected"] = closed
    for name in audit.SNAPS:
        docs[name] = dict(version=1, archival=name.endswith("Archival"), phase="published", resume="none",
                          creditPublicationPending=False, target=None, holdReason=None, materialRecovery=dict(held=False, missingOnPage=0, reason=None),
                          checkpoint=dict(block=h(39), profile=pub["profile"], audited=True), pruningPoint=h(41), importEpoch=1,
                          stable=True, anticoneSynced=True, utxosStarted=False, utxosImported=False, virtualDaa=13,
                          comparison=dict(result="equal", archivalTip=pub["tip"], archivalVirtualDaa=13, differentFields=[]),
                          publication=pub.copy())
    work = dict(used=1, open=0, unused=1, retainedBodyBytes=32, openFragmentsLeft=0, unusedFragmentAllowance=4,
                reservedFragmentTurnsLeft=4, reservedDecisionTurnsLeft=1, maximumCases=1, maximumAcceptedBytes=32,
                maximumCompleted=1, maximumLastDaa=10, maximumFinalBlock=h(61), maximumFinalFeesSompi="16")
    registration = dict(originalBlock=c["origin"], closeBlock=c["close"], registrationKey=c["registration"],
                        serviceReadError=None, originalDeadlineExclusive=14,
                        paidSplitFilingPolicy=dict(cases_per_claim=2, witness_bytes=32, chunk_bytes=8, min_fee_per_part=3),
                        appliedClock=dict(acceptedDaa=4, noticeUntilInclusive=7, hardUntilInclusive=13,
                                          materialUntilInclusive=14, liabilityUntilInclusive=16, reservedEvidenceBytes=640,
                                          sourceBodyBytes=5000, maxPositionTiles=1),
                        paidSplitFilingUsage=dict(contractReservedBytes=640, lifetimeSlotsUsed=1, openSlots=0, remainingSlots=1, protectedRemainder=work))
    for name in audit.COURT:
        docs[name] = dict(kind="palwCourtState", selectedBlock=pub["tip"], claimId=c["claim"],
                          winnerCourtContract=copy.deepcopy(registration))
    def sample(stage):
        cold = stage == "cold"
        return audit.MARK + json.dumps(dict(stage=stage, schema=1, genesis=pub["genesis"], profile=pub["profile"],
            tip=pub["tip"] if cold else h(41), daa=12 if cold else 7, palw=pub["palw"] if cold else h(42), contract=c,
            status=dict(noticeUntil=7, splitOpen=not cold, outcome="Pending", refutation=False)))
    logs = dict(served=sample("served"), prunedRestart="P "+sample("cold"), archivalRestart="A "+sample("cold"),
                pruned="\n".join(["Starting IBD with headers proof with peer P",
                    "Received headers proof with overall 45 headers (30 unique)",
                    "imported PALW state and validated class material for pruning point "+h(38),
                    "Header download stage of IBD with headers proof completed successfully from P. Committed staging consensus.",
                    f"IBD: 12 missing block bodies to sync from peer P (header sync complete; first {h(50)} DAA 1, last {pub['tip']} DAA 12)",
                    "IBD with peer P completed successfully"]),
                archival=f"IBD: 12 missing block bodies to sync from peer A (header sync complete; first {h(50)} DAA 1, last {pub['tip']} DAA 12)\nIBD with peer A completed successfully")
    return logs, docs


class Readbacks(unittest.TestCase):
    def test_single_original_join_does_not_count_retry_twice_or_grant_payment(self):
        logs, docs = exports()
        with tempfile.TemporaryDirectory() as root:
            def pin(value):
                b = (value if isinstance(value, str) else json.dumps(value)).encode()
                (Path(root)/digest(b)).write_bytes(b)
                return digest(b)
            index = pin({k: pin(v) for k, v in {**logs, **docs}.items()})
            result = audit.check(root, index)
            self.assertEqual(result["delivery"]["measuredByLayer"]["http1_stream"],
                             dict(forward=7, reverse=0, retryForward=1, retryReverse=0))
            self.assertEqual(result["delivery"]["charged_wire_allowance_bytes"], 63)
            self.assertEqual(result["court"]["maximumCompleted"], 1)
            self.assertFalse(result["court"]["refutationObserved"])
            self.assertTrue(result["disputePending"])
            self.assertIsNone(result["paymentConfirmed"])
            (Path(root)/pin(logs["served"])).write_bytes(b"altered")
            with self.assertRaises(ValueError):
                audit.check(root, index)

    def test_staged_only_or_other_tip_or_root_is_not_restoration(self):
        for name, old, new in [("pruned", "Committed staging consensus.", "retry"),
                               ("served", h(22), h(70)), ("archival", "completed successfully", "completed with error"),
                               ("prunedRestart", h(4), h(90)), ("archivalRestart", h(31), h(92))]:
            logs, docs = exports()
            logs[name] = logs[name].replace(old, new)
            with self.subTest(name=name, field=old), self.assertRaises(ValueError):
                audit.reconcile(logs, docs)

    def test_body_only_replay_requires_both_nodes_to_fetch_the_original(self):
        logs, docs = exports()
        docs["plan"].update(pruningStart=None)
        logs["pruned"] = "IBD: " + logs["pruned"].split("IBD: ")[-1]
        docs["warmPruned"].update(importEpoch=0)
        self.assertEqual(audit.reconcile(logs, docs)["status"], "joined")
        logs["pruned"] = logs["pruned"].replace("DAA 1,", "DAA 5,")
        with self.assertRaises(ValueError):
            audit.reconcile(logs, docs)

    def test_missing_limits_changed_origin_or_delivery_reset_hold(self):
        for mutate in [
            lambda d: d["coldArchival"].update(holdReason="pending"),
            lambda d: d["warmPruned"]["checkpoint"].update(block=h(89)),
            lambda d: d["warmCourt"]["winnerCourtContract"]["appliedClock"].update(acceptedDaa=5),
            lambda d: d["plan"]["bounds"].update(jobTokens=9),
            lambda d: d["plan"]["bounds"].update(latestFilingDaa=11),
            lambda d: d["resumed"]["rows"][1]["resident"]["subject"].update(original=h(95)),
            lambda d: d["interrupted"]["rows"][1]["duty"].update(site="B"),
            lambda d: d["interrupted"]["rows"][1]["observed"][0].update(forward_bytes="4"),
            lambda d: d["collected"]["axes"][0]["period"].update(stopped_ms=0),
            lambda d: d["collected"].update(physical_axes=[]),
            lambda d: d["collected"]["physical_axes"][1].update(bytes="8", observed_interval_bps="6400"),
            lambda d: d["coldPruned"]["publication"].update(profileFault=True),
            lambda d: d["collected"]["rows"].pop(),
        ]:
            logs, docs = exports()
            mutate(docs)
            with self.subTest(line=mutate.__code__.co_firstlineno), self.assertRaises(ValueError):
                audit.reconcile(logs, docs)


if __name__ == "__main__":
    unittest.main()
