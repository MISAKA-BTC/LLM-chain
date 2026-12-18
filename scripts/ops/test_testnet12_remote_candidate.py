from copy import deepcopy
import unittest

from testnet12_remote_candidate import E, ROOT, IDENTITY, check, read


class CandidateCapture(unittest.TestCase):
    def setUp(self):
        registry = read(ROOT/"devnet-seven-1216/registry.json")["classes"]
        point = dict(block="aa"*64, daa=41, blue=70, virtualDaa=41, nowDaa=42)
        data = []
        for m in registry:
            k = m["classId"]
            facts = dict(chainPoint=point["block"], available=True, classId=k, bondKnown=True,
                         isBaseClass=m["label"] == "PALW-BASE-0", bondRegisteredPubkey="01"*2592,
                         daaScore=41, notReadyReason="MAD2 authority is not enrolled at the selected parent")
            admission = dict(selectedBlock=point["block"], selectedDaa=41, nowDaa=42, authorityEnrolled=False,
                             model=dict(model=k, miningAuthorized=False))
            data.append(dict(model=k, facts=facts, admission=admission))
        bond, = [r["bond"] for r in read(E/"submission-routes-303.json")["groups"] if r["bond"].startswith("e3469ff8")]
        header = dict(daaScore=41, blueScore=73, parentsByLevel=[[point["block"], "bb"*64]])
        self.rows = [deepcopy(dict(who=dict(IDENTITY, peer=str(i)), start=i, end=i+5, cp=point, stable=True, synced=True,
                                   data=data, bond=bond, parents=list(header["parentsByLevel"][0]), header=header)) for i in range(4)]

    def test_two_distinct_clocks_and_three_blue_steps(self):
        for n in (3, 4):
            result = check(self.rows[:n])
            self.assertEqual((result["responses"], result["candidateDaa"], result["candidateBlue"]), (7*n, 41, 73))

    def test_peer_identity_order_overlap_and_parent_set(self):
        variants = [
            lambda row: row["who"].update(peer="0"),
            lambda row: row.update(start=5),
            lambda row: row.update(stable=False),
            lambda row: row.update(synced=False),
            lambda row: row["header"].update(parentsByLevel=[["aa"*64]]),
            lambda row: row["header"].update(blueScore=72),
        ]
        for alter in variants:
            rows = deepcopy(self.rows)
            alter(rows[-1])
            with self.assertRaises(ValueError):
                check(rows)

    def test_unanimous_but_incoherent_responses(self):
        for alter in (
            lambda row: row["data"][1]["facts"].update(daaScore=42),
            lambda row: row["header"].update(daaScore=42),
            lambda row: row["data"][2]["admission"].update(nowDaa=41),
            lambda row: row["data"][0]["facts"].update(chainPoint="bb"*64),
            lambda row: row["data"][0]["facts"].update(notReadyReason=""),
            lambda row: row["data"][-1].update(model=row["data"][0]["model"]),
        ):
            rows = deepcopy(self.rows)
            for row in rows:
                alter(row)
            with self.assertRaises(ValueError):
                check(rows)

    def test_capture_pins_all_peers_before_query_and_rechecks_each(self):
        from threading import Barrier
        from unittest.mock import patch
        from testnet12_remote_candidate import collect_aligned

        pins = [0] * 4
        meeting = Barrier(4, timeout=5)

        class Client:
            def __init__(self, i, row):
                self.i = i
                self.row = row
                self.data = {d["model"]: d for d in row["data"]}

            def call(self, method, args):
                if method == "getBlockTemplate":
                    if not all(pins):
                        raise AssertionError("template requested before every peer was pinned")
                    meeting.wait()
                    return dict(isSynced=True, block=dict(header=self.row["header"]))
                if method != "getPalwProducerFacts":
                    raise AssertionError(method)
                return dict(self.data[args["classId"]]["facts"], palwRetentionDir="private", lockedBondOutpoints=[])

        def pin(peer):
            pins[peer.i] += 1
            row = peer.row
            return row["who"], row["cp"], row["parents"]

        clients = [Client(i, r) for i, r in enumerate(self.rows)]
        with patch("testnet12_paid_producer._pin", pin), patch("testnet12_public_fence_observe.admission_read",
                                                               lambda c, k: c.data[k]["admission"]):
            captured = collect_aligned(clients, self.rows[0]["bond"], "read-only")
        self.assertEqual(pins, [2] * 4)
        self.assertEqual(check(captured)["responses"], 28)
        self.assertTrue(all(set(d["facts"]).isdisjoint({"palwRetentionDir", "lockedBondOutpoints"})
                            for row in captured for d in row["data"]))

    def test_capture_cannot_share_a_client(self):
        from testnet12_remote_candidate import collect_aligned

        with self.assertRaises(ValueError):
            collect_aligned([object()] * 4, self.rows[0]["bond"], "read-only")
