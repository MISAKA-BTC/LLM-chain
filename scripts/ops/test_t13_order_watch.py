import json
import unittest
from unittest.mock import Mock, patch

import t13_order_watch as w

GENESIS, TIP, ORDER, ROOT, MODEL, OWNER = [c * 128 for c in "123456"]


def pin(epoch=3):
    return dict(genesis=GENESIS, params="7"*64, schedule="8"*64, importEpoch=epoch, peer=f"peer{epoch}")


def order(**changes):
    data = dict(orderId=ORDER, model=MODEL, owner=OWNER, buy=False, status="partial",
                tick="70", lots="2", filledLots="1", remainingLots="1", lotAtoms="10",
                heldSompi="0", heldAtoms="10", releasedSompi="0", releasedAtoms="0",
                grossSompi="6650", burnSompi="332", creatorSompi="0", expiresMs="120000", deadlineDaa="91",
                marketOriginElapsedMs="100", marketElapsedMs="700", marketMaxStepMs="500", marketLagMs="200",
                walletAtoms=str(2**100 + 1), settlement="provisional")
    return dict(data, **changes)


def reply(epoch=3, **changes):
    doc = dict(version=1, kind=w.VIEW, found=True, orderId=ORDER, importEpoch=str(epoch),
               selectedBlock=TIP, selectedDaa="26", selectedBlue="84", genesis=GENESIS,
               consensusParamsId="7"*64, consensusScheduleId="8"*64, nativePostStateRoot=ROOT,
               readOnly=True, rateClockElapsedMs="1000", rateClockAbsoluteMs="2000", state=order())
    doc.update(changes)
    return dict(available=True, nowDaa=int(doc["selectedDaa"]), found=doc["found"], viewJson=json.dumps(doc))


def observation(epoch=3, tip=TIP, **changes):
    return w.decode(reply(epoch, selectedBlock=tip, **changes), pin(epoch), tip, ORDER)


class OrderWatch(unittest.TestCase):
    def test_clock_lag_and_exact_amounts(self):
        state = observation()["state"]
        self.assertEqual(state["walletAtoms"], str(2**100 + 1))
        self.assertEqual(state["marketLagMs"], "200")
        for patch_row in [dict(walletAtoms=1), dict(walletAtoms=str(2**128)), dict(tick="070"),
                          dict(heldAtoms="0"), dict(filledLots="2"), dict(marketLagMs="199"),
                          dict(remainingLots="2"), dict(buy=1), dict(settlement="final"),
                          dict(status="open"), dict(orderId=TIP), dict(grossSompi="0")]:
            with self.subTest(patch_row=patch_row), self.assertRaises(ValueError):
                observation(state=order(**patch_row))

    def test_bid_hold_and_price_improvement(self):
        bid = dict(buy=True, heldSompi="7000", heldAtoms="0", grossSompi="6000", releasedSompi="1000")
        self.assertEqual(observation(state=order(**bid))["state"]["heldSompi"], "7000")
        with self.assertRaises(ValueError):
            observation(state=order(**dict(bid, releasedSompi="999")))

    def test_unfilled_is_not_open_after_terminal_release(self):
        for status in ["cancelled", "expired", "self-match-prevented", "filled"]:
            done = status == "filled"
            closed = order(status=status, filledLots="2" if done else "1", heldAtoms="0",
                           remainingLots="0", releasedAtoms="0" if done else "10", expiresMs=None, deadlineDaa=None)
            self.assertEqual(observation(state=closed)["state"]["status"], status)
            with self.assertRaises(ValueError):
                observation(state=dict(closed, remainingLots="1"))

    def test_missing_or_private_does_not_disclose_state(self):
        self.assertIsNone(observation(state=None, found=False)["state"])
        with self.assertRaises(ValueError):
            observation(found=False)
        with self.assertRaises(ValueError):
            w.decode(dict(reply(), found=False), pin(), TIP, ORDER)

    def test_pinned_subject_and_import(self):
        for bad in [dict(orderId=OWNER), dict(importEpoch="0"), dict(consensusParamsId="f"*64),
                    dict(genesis=MODEL), dict(selectedBlock=ROOT), dict(readOnly=False), dict(version=True)]:
            with self.assertRaises(ValueError):
                w.decode(reply(**bad), pin(), TIP, ORDER)
        with self.assertRaises(ValueError):
            w.decode(dict(reply(), viewJson='{"a":1,"a":2}'), pin(), TIP, ORDER)
        with self.assertRaises(ValueError):
            w.decode(dict(reply(), nowDaa=25), pin(), TIP, ORDER)

    def test_every_peer_must_agree_even_with_distinct_local_epochs(self):
        rows = [(str(i), "devnet-1", observation(i)) for i in range(3)]
        self.assertEqual(w.compare(rows), observation())
        for bad in [rows[0], ("4", "devnet-2", observation()), ("4", "devnet-1", observation(nativePostStateRoot=OWNER)),
                    ("4", "devnet-1", observation(state=order(walletAtoms="0")))]:
            with self.assertRaises(ValueError):
                w.compare(rows + [bad])

    def test_read_checks_both_peer_identities_and_exact_rpc_key(self):
        observed = []
        for i in [3, 5]:
            dag = dict(network="devnet-1", sink=TIP)
            info = dict(isSynced=True, p2pId=str(i))
            status = dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                          importSessionEpoch=i, consensusParamsId=pin()["params"],
                          consensusScheduleId=pin()["schedule"], genesisHash=GENESIS)
            peer = Mock()
            peer.call.side_effect = [dag, info, status, reply(i), info, status, dag]
            observed.append(w.read(peer, GENESIS, ORDER))
            calls = peer.call.call_args_list
            self.assertEqual([call.args[0] for call in calls], [
                "getBlockDagInfo", "getInfo", "getPalwNodeStatus", "getPalwFenceSchedule",
                "getInfo", "getPalwNodeStatus", "getBlockDagInfo"])
            self.assertEqual(calls[3].args[1], dict(view=w.VIEW, key=f"{TIP}/{ORDER}"))
        self.assertEqual(w.compare(observed), observation())

    @patch("t13_order_watch.identity")
    def test_moving_tip_and_changed_import(self, identity):
        dag = dict(network="devnet-1", sink=TIP)
        peer = Mock()
        for after, final in [(dict(dag, sink=MODEL), pin()), (dag, pin(4))]:
            identity.side_effect = [pin(), final]
            peer.call.side_effect = [dag, reply(), after]
            with self.assertRaises(ValueError):
                w.read(peer, GENESIS, ORDER)
        peer.call.side_effect = [dict(network="testnet-12")]
        with self.assertRaises(ValueError):
            w.read(peer, GENESIS, ORDER)

    @patch("t13_order_watch.time.sleep")
    def test_reorg_replaces_quantities_then_absence_or_disconnect_clears_them(self, _):
        old = observation()
        new = observation(tip=MODEL, selectedDaa="25", state=order(status="resting", filledLots="0",
                          grossSompi="0", burnSompi="0", remainingLots="2", heldAtoms="20"))
        hidden = observation(state=None, found=False)
        events = []
        def reader(port, *_):
            if len(events) == 3:
                raise ConnectionError()
            return str(port), "devnet-1", [old, new, hidden][len(events)]
        w.watch([1, 2], GENESIS, ORDER, 4, 1000, events.append, reader)
        self.assertEqual([e["action"] for e in events], ["replace", "replace", "not-observed", "withdraw"])
        self.assertEqual(events[1]["observation"]["state"]["filledLots"], "0")
        self.assertIsNone(events[-1]["observation"])
        self.assertEqual(events[-1]["validForUs"], 0)

    @patch("t13_order_watch.wait", return_value=(set(), {"late"}))
    def test_late_reply_cannot_replace_withdrawal(self, _):
        events = []
        w.watch([1, 2], GENESIS, ORDER, 1, 1000, events.append,
                lambda p, *_: (str(p), "devnet-1", observation()))
        self.assertEqual(events[0]["reason"], "deadline")
        self.assertIsNone(events[0]["observation"])


if __name__ == '__main__':
    unittest.main()
