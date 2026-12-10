from pathlib import Path
import io
import unittest
from unittest.mock import patch, Mock

from remaining_owner_pending_v1 import normal_operation_locks, propagated_pending


class Peer:
    def __init__(self, pages, sinks=None):
        self.pages = iter(pages)
        self.sinks = iter(sinks) if sinks else None

    def call(self, method, params=None):
        if method == "getBlockDagInfo":
            return {"sink":next(self.sinks) if self.sinks else "s"}
        assert method == "getMempoolEntries" and params == dict(includeOrphanPool=True,filterTransactionPool=False)
        return {"mempoolEntries":next(self.pages)}


def tx(identifier="a", payload=""):
    return {"transactionId":identifier,"transaction":dict(version=1,inputs=[],outputs=[],lockTime=0,
            subnetworkId="",gas=0,payload=payload,mass=100)}


def observe(peers, seconds=30, ticks=None):
    def verify(index, row):
        if row["transactionId"]!="a":
            raise RuntimeError("wrong native id")
        return dict(row,node=index)
    return propagated_pending(peers,"s",verify,seconds=seconds,delay=0,
        clock=(lambda:next(ticks)) if ticks else (lambda:0),sleep=lambda _:None)


class RemainingOwnerTests(unittest.TestCase):
    def test_wait_for_propagation(self):
        peers=[Peer([[tx()],[tx()]]) for _ in range(3)]+[Peer([[],[tx()]])]
        self.assertEqual([r["node"] for r in observe(peers)],[1,2,3,4])

    def test_empty_does_not_mask_wrong_entry_elsewhere(self):
        for bad in ([tx("b")],[tx(),tx()],[tx(payload="bad")]):
            peers=[Peer([[]]),Peer([[tx()]]),Peer([bad]),Peer([[tx()]])]
            with self.subTest(bad=bad),self.assertRaises(RuntimeError):
                observe(peers)

    def test_timeout_drift_and_eviction(self):
        with self.assertRaisesRegex(RuntimeError,"timed out"):
            observe([Peer([[]]) for _ in range(4)],1,iter([0,1]))
        for sinks in (["moved"],["s","moved"]):
            with self.assertRaisesRegex(RuntimeError,"drifted"):
                observe([Peer([[tx()]],sinks)]+[Peer([[tx()]]) for _ in range(3)])
        with self.assertRaisesRegex(RuntimeError,"disappeared"):
            observe([Peer([[tx()],[]])]+[Peer([[],[]]) for _ in range(3)])

    def test_locks_and_disk_floor(self):
        opened=Mock(side_effect=lambda *args: io.BytesIO())
        with patch.object(Path,"open",opened), patch("fcntl.flock") as flock, patch("shutil.disk_usage",return_value=Mock(free=24719239749)):
            with self.assertRaisesRegex(RuntimeError,"disk floor"), normal_operation_locks(Path("/fleet/ev")):
                self.fail("under-floor operation entered")
            self.assertEqual(flock.call_count,2)
            self.assertEqual(opened.call_count,2)

    def test_generated_native_entrypoints(self):
        from install_remaining_owner_drills import contents
        files=contents()
        life=files["normal_owner_replacement_v5.py"].decode()
        plan=files["prepare_replacement_pacing_plan_v5.py"].decode()
        batch=files["normal_retired_replacement_batch_v3.py"].decode()
        self.assertIn('"--key-stdin","--payer-key-file",owner["seedPath"],"--expect-collateral"',life)
        self.assertIn('normal_operation_locks(EV):main()',life)
        self.assertIn('normal_operation_locks(EV):main()',plan)
        self.assertIn('normal_owner_replacement_v5 import (EV, PLAN_SHA, plan_file, current, pending',plan)
        self.assertIn('retained_prefix(ctx,plan,p["keys"],prefix)',batch)
        self.assertIn('normal_owner_replacement_v4 as native',batch)
        self.assertIn('advance_retired_producer_workers_v2.py',batch)
