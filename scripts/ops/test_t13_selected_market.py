"""Synthetic read-only observations. No network, clock, DB or signing."""
import copy
import json
import unittest

import t13_selected_market as selected


def h(i):
    return f"{i:0128x}"


def cut(i, plan):
    tip, root = h(i+10), h(i+100)
    pub = dict(genesis=plan["genesis"], network=plan["network"], consensusParamsId=plan["params"],
               consensusScheduleId=plan["scheduleId"], profileId=plan["profile"], version=1, tip=tip,
               daa=str(i+1), externalWithdrawalAuthorized=False)
    sample = {k: dict(limit="2", used=str(i), remaining=str(2-i)) for k in selected.DIMS}
    safe = dict(block=h(80), root=h(81))
    sample.update(generation=str(i), latestRoot=root, checkpoint=safe)
    cap = dict(**pub, sample=sample, kind=selected.CAPACITY, status="observed")
    row = dict(status="not-found")
    if i:
        row = dict(orderId=h(2), owner=h(4), model=h(3), buy=True, lotAtoms="10", heldAtoms="0",
                   status="filled", filledLots="1", remainingLots="0", lots="1",
                   fills=[dict(block=tip, tradeSequence="1", tradeIndex="0", lots="1", maker=h(2), taker=h(5))])
    obs = dict(**pub, kind=selected.ORDER, order=h(2), safe=safe, generation=str(i), status="provisional" if i else "not-observed",
               latest=dict(block=tip, root=root, daa=pub["daa"], row=row))
    position = dict(parent=tip, root=root, model=h(3), quantityProfile="MOE3", decimals=8, balanceAtoms=str(10*i),
                    settlement=dict(status="provisional", profile=h(6), safe=safe))
    probes = {h(2): dict(order=obs, position=position, orderNs=15+i*100, balanceNs=18+i*100)}
    return dict(startNs=10+i*100, endNs=20+i*100, node="host", epoch=1, tip=tip, daa=i+1,
                metrics=dict(residentSetSize=1, storageSizeBytes=1, diskIoReadBytes=0, diskIoWriteBytes=0),
                capacity=cap, probes=probes)


class Selected(unittest.TestCase):
    def setUp(self):
        self.plan = dict(session="fixture", network="devnet", genesis=h(1), params="1"*64, scheduleId="2"*64,
                         profile=h(6), samples=2, intervalMs=1, maxGapMs=100, orders=[
                             dict(tx=h(2), model=h(3), owner=h(4), buy=True)],
                         slots=[dict(generation=1, round=2, slot=i) for i in (5, 6)])
        self.points = [cut(i, self.plan) for i in (0, 1)]
        actual = dict(accepting=h(11), carrier=h(12), signedRound=9, permitIndex=1)
        state = dict(freezeBlock=h(15), creditSet=h(16), reservation=h(17), allocationPolicy=h(18),
                     scheduleId=h(19), firstSlot=5, endSlotExclusive=7, eligible=True,
                     observation=dict(originMs=0, elapsedMs=7000, slotMs=1000,
                                      execMask="0000000000000020", consumption=actual),
                     assignment=[h(13), "Transactions"])
        self.slots = {"5": dict(generation=1, round=2, state=state),
                      "6": dict(generation=1, round=2, state=dict(state, eligible=False, assignment=None,
                                observation=dict(state["observation"], consumption=None)))}
        self.history = [dict(block=h(10+i), daa=1+i, blockKind="REAL", algo=9) for i in range(2)]
        self.history[1]["parent"] = h(10)
        for row in self.slots.values():
            row["point"] = h(11)
        self.producer = dict(block=h(12), slot=5, work=h(13), algo=10, kind="execTx", round=9, permitIndex=1, ns=54)
        self.candidates = [self.producer, dict(block=h(11), algo=9, kind="palw", ns=55)]
        self.probe = self.points[1]["probes"][h(2)]

    def summary(self):
        pinned = selected.digest(json.dumps(self.plan).encode())
        lines = [json.dumps(dict(plan=pinned, ordinal=i, point=p)) for i, p in enumerate(self.points)]
        lines.append(json.dumps(dict(plan=pinned, slots=self.slots, history=self.history)))
        events = ["TX09_GENERATED "+json.dumps(o) for o in self.candidates]
        events.extend("TX09_BATCH_ORDER "+json.dumps(dict(tx=h(2), submittedNs=t)) for t in (48, 40))
        return selected.summarize(self.plan, pinned, lines, events)

    def test_first_submit_full_debit_and_control_slot(self):
        self.candidates.extend([self.producer, dict(self.producer, block=h(20))])
        report = self.summary()
        self.assertEqual(report["result"], "OBSERVATIONS_ONLY")
        pace = report["pace"]
        self.assertEqual((pace["planned"], pace["accepted"], pace["duplicateCandidates"], pace["repeatedLogEntries"]),
                         (1, 1, 1, 1))
        self.assertFalse(pace["seconds"][1]["allowed"])
        self.assertEqual(report["latency"]["submitToBalanceNs"]["p99"], 78)
        self.assertEqual(report["latency"]["fillToBalanceReadNs"]["maximum"], 3)

    def test_submission_and_generation_do_not_imply_selected_acceptance(self):
        self.slots["5"]["state"]["observation"]["consumption"] = None
        report = self.summary()
        self.assertEqual((report["result"], report["pace"]["accepted"]), ("HOLD", 0))

    def test_schedule_hole_old_clock_or_foreign_acceptance_is_not_zero(self):
        original = self.slots
        for field, value in (("consumption", dict(carrier=h(12), accepting=h(99))),
                             ("elapsedMs", 5999), ("execMask", "0000000000000000")):
            self.slots = copy.deepcopy(original)
            self.slots["5"]["state"]["observation"][field] = value
            with self.assertRaises(ValueError):
                self.summary()
        del self.slots["5"]
        with self.assertRaisesRegex(ValueError, "missing or additional slot"):
            self.summary()

    def test_replayed_capture_binds_each_edge_round_and_auction_to_the_last_selected_read(self):
        for target, name, value, error in (
            (self.history[-1], "parent", h(100), "disconnected"),
            (self.slots["5"], "point", h(100), "different selection"),
            (self.slots["6"]["state"], "scheduleId", h(100), "conflicting frozen"),
            (self.slots["6"]["state"], "firstSlot", 4, "conflicting frozen"),
        ):
            old = target[name]
            target[name] = value
            with self.assertRaisesRegex(ValueError, error):
                self.summary()
            target[name] = old
        row = self.probe["order"]["latest"]["row"]
        row.update(status="closed", fills=[], clearing=dict(period="0", model=h(3), block=h(11), receipt=h(104)))
        self.assertEqual(self.summary()["result"], "OBSERVATIONS_ONLY")
        row["clearing"]["block"] = h(105)
        with self.assertRaisesRegex(ValueError, "fill not on sampled branch"):
            self.summary()

    def test_sell_hold_cannot_masquerade_as_a_fill(self):
        order = self.plan["orders"][0]
        order["buy"] = False
        row = self.probe["order"]["latest"]["row"]
        row.update(buy=False, remainingLots="1", filledLots="0", heldAtoms="10", fills=[], status="resting")
        self.probe["position"]["balanceAtoms"] = "0"
        self.points[0]["probes"][h(2)]["position"]["balanceAtoms"] = "10"
        self.assertEqual(self.summary()["result"], "HOLD")

    def test_cut_generation_reorg_duplicate_and_partial_observations(self):
        latest = self.probe["order"]["latest"]
        row = latest["row"]
        for where, key, wrong in ((self.probe["order"], "generation", "0"),
                                  (self.probe["position"], "root", h(99)),
                                  (self.probe["position"], "balanceAtoms", "9"),
                                  (self.history[-1], "block", h(41)),
                                  (row, "fillsTruncated", True),
                                  (row, "fills", row["fills"]*2)):
            old = where.get(key, False)
            where[key] = wrong
            with self.assertRaises(ValueError):
                self.summary()
            where[key] = old


if __name__ == "__main__":
    unittest.main()
