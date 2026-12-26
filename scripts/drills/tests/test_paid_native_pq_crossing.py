"""Crossing evidence is a consistency check; these are synthetic controller inputs."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_native_pq_history import history, progress, verify_history
from paid_devnet_archival_readback import verify_phase
from paid_native_pq_crossing import check_terminal, fence


class NativeCrossing(unittest.TestCase):
    def setUp(self):
        self.ids = list("abcd")
        self.manifest = dict(nativePqTrial=dict(activationDaa=64), recoveryDaa=40, genesis="1"*128)
        self.events = [dict(originMs=1, requestedMs=1, genesis=self.manifest["genesis"], peers=self.ids,
                            nativeActivation=64, recovery=40, privateClock=True)]
        stamp = 1
        for i in range(67):
            score = max(i-1, 0)
            point = dict(sink=f"{i+3:0128x}" if i else self.manifest["genesis"],
                         daa=score, blue=i, virtual=i, timestamp=i+1)
            if i:
                stamp += 120000
                before = self.events[-1]["point"]
                self.events.append(dict(requestedMs=stamp, clockAcknowledged=4, permittedParent=before["sink"],
                                        virtualDaa=before["virtual"], whenNs=stamp*1000000))
                point.update(algo=8, transactions=1, parent=before["sink"], parents=[before["sink"]],
                             parentRoot="a"*128)
            fences = [dict(activationDaa=64, virtualDaa=i, armed=i >= 64) for _ in self.ids]
            self.events.append(dict(requestedMs=stamp, point=point, fences=fences, importEpochs=[0]*4))
        self.events.append(dict(requestedMs=stamp, stoppedAt=point, count=66, privateClock=True, publicMeasurement=False))

    def test_separate_active_extension(self):
        base = self.events[-2]
        point = base["point"]
        stamp = base["requestedMs"]
        anchor = dict(extension=True, terminal=point, timestampMs=stamp, originMs=1, epochs=[0]*4, sha256="b"*64)
        events = [dict(self.events[0], requestedMs=stamp, priorSha256=anchor["sha256"]), base]
        for blue in range(67, 77):
            stamp += 120000
            events.append(dict(requestedMs=stamp, clockAcknowledged=4, permittedParent=point["sink"],
                               virtualDaa=point["virtual"], whenNs=stamp*1000000))
            point = dict(point, parent=point["sink"], parents=[point["sink"]], sink=f"{blue+3:0128x}",
                         blue=blue, daa=blue-1, virtual=blue, timestamp=blue+1)
            events.append(dict(requestedMs=stamp, point=point, importEpochs=[0]*4,
                               fences=[dict(activationDaa=64, virtualDaa=blue, armed=True)]*4))
        events.append(dict(self.events[-1], requestedMs=stamp, stoppedAt=point, count=10))
        self.assertEqual(history(events, self.manifest, self.ids, prior=anchor)[2], set())
        for prior in (None, dict(anchor, extension=False), dict(anchor, sha256="a"*64)):
            with self.assertRaises(ValueError):
                history(events, self.manifest, self.ids, prior=prior)
        with self.assertRaises(ValueError):
            history(events[:-3]+[dict(events[-1], count=9, stoppedAt=events[-4]["point"],
                                      requestedMs=stamp-120000)], self.manifest, self.ids, prior=anchor)
        altered = deepcopy(events)
        altered[3]["point"]["timestamp"] = altered[3]["requestedMs"]+132_001
        with self.assertRaisesRegex(ValueError, "observed clock lead"):
            history(altered, self.manifest, self.ids, prior=anchor)
        events[3]["point"]["transactions"] = 2
        with self.assertRaises(ValueError):
            history(events, self.manifest, self.ids, prior=anchor)

    def test_transition_has_distinct_virtual_and_selected_scores(self):
        points, steps, cuts, repairs = history(self.events, self.manifest, self.ids)
        self.assertEqual(len(steps), 66)
        self.assertEqual((points[64]["virtual"], points[64]["daa"]), (64, 63))
        self.assertEqual(cuts, {39, 40, 41, 63, 64, 65})

    def test_reject_missing_reordered_or_misbound_events(self):
        for index in (1, 2, 64, -2, -1):
            events = deepcopy(self.events)
            events.pop(index)
            with self.subTest(index=index), self.assertRaises((ValueError, KeyError)):
                history(events, self.manifest, self.ids)
        for index, changes in [(2, dict(clockAcknowledged=3)), (2, dict(permittedParent="a"*128)),
                               (2, dict(whenNs=999)), (3, dict(importEpochs=[1]*4)),
                               (3, dict(requestedMs=2)), (-1, dict(publicMeasurement=True))]:
            events = deepcopy(self.events)
            events[index].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                history(events, self.manifest, self.ids)
        for value in (False, 1):
            events = deepcopy(self.events)
            events[129]["fences"][2]["armed"] = value
            with self.assertRaises(ValueError):
                history(events, self.manifest, self.ids)

    def test_one_relay_per_peer_on_exact_selected_child(self):
        attempt = dict(parent=self.events[3]["point"], observed=self.events[5]["point"],
                       action="relay", genesis=self.manifest["genesis"], hub="a", leaf="b")
        record = dict(startupAttempt=attempt, requestedMs=self.events[4]["requestedMs"])
        self.events.insert(5, record)
        self.assertEqual(len(history(self.events, self.manifest, self.ids)[3]), 1)
        for key, value in (("observed", self.events[3]["point"]), ("leaf", "a"), ("action", "resign")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                altered = deepcopy(self.events)
                altered[5]["startupAttempt"][key] = value
                history(altered, self.manifest, self.ids)
        for case in ("import", "skip"):
            altered = deepcopy(self.events)
            for row in altered:
                if "point" in row:
                    if case == "import":
                        row["importEpochs"] = [1]*4
                    elif row["point"]["blue"] >= 2:
                        row["point"]["blue"] += 1
            with self.subTest(case=case), self.assertRaisesRegex(ValueError, "startup context|selected child"):
                history(altered, self.manifest, self.ids)
        self.events.insert(5, record)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            history(self.events, self.manifest, self.ids)

    def test_reopened_virtual_must_match_before_shutdown(self):
        terminal = self.events[-1]["stoppedAt"]
        record = dict(checkpoint=dict(block=terminal["sink"], daa=65, parentDaa=64),
                      nodes=[dict(selectedDaa=65, virtualDaa=66) for _ in range(4)])
        check_terminal(record, 64, terminal)
        record["nodes"][-1]["virtualDaa"] = 67
        with self.assertRaises(ValueError):
            check_terminal(record, 64, terminal)

    def test_rpc_flags_require_the_exact_point(self):
        peer = Mock()
        for score, armed in [(63, False), (64, True), (65, True), (64, False)]:
            doc = dict(kind="palwFenceSchedule", network="devnet-1", nowDaa=score,
                       fences=[dict(name="native_pq_v1", scheduled=True, activationDaa=64, armed=armed)])
            peer.call.return_value = dict(available=True, found=True, viewJson=json.dumps(doc))
            if score == 64 and not armed:
                with self.assertRaises(ValueError):
                    fence(peer, score, 64)
            else:
                self.assertIs(fence(peer, score, 64)["armed"], armed)

    def test_saved_repair_and_final_carriage_bound_to_both_restarts(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        home = Path(folder.name)
        path = home / "crossing"
        path.mkdir()
        events = self.events
        genesis = self.manifest["genesis"]
        final = events[-1]["stoppedAt"]
        attempt = dict(parent=events[3]["point"], observed=events[5]["point"],
                       action="relay", genesis=genesis, hub="a", leaf="b")
        events.insert(5, dict(startupAttempt=attempt, requestedMs=events[4]["requestedMs"]))
        connected = home/"connected.json"
        connected.write_bytes(progress.canonical(dict(genesis=genesis, peers=self.ids, originMs=1)))
        intent = path / f'startup-relay-{attempt["parent"]["sink"]}-1.json'
        intent.write_bytes(progress.canonical(attempt))
        (path/"progress.jsonl").write_bytes(b"".join(progress.canonical(e).rstrip()+b"\n" for e in events))
        (path/"heartbeat-permit.submitted-child").write_bytes(bytes.fromhex(final["parent"]+final["sink"]))
        stamp = events[-1]["requestedMs"]
        (path/"clock").write_bytes(progress.canonical(dict(version=1, genesis=genesis, timestampMs=stamp)))
        start = "[test-clock] isolated simulated wall clock starts at {}; monotonic timers remain real\n"
        ticks = "".join(f"[private-historical-clock] requested_ms={t} observed_ms={t}\n"
                        for t in (e["requestedMs"] for e in events if "clockAcknowledged" in e))
        for i in range(1, 5):
            node = home/f"node-{i}"
            node.mkdir()
            (node/"100.log").write_text(start.format(1)+ticks)
            (node/"200.log").write_text(start.format(stamp))
        identity = dict(genesis=genesis, params="1"*64, schedule="2"*64)
        self.manifest.update(network="devnet-1", consensusParamsId=identity["params"],
                             consensusScheduleId=identity["schedule"], utxoCommitment="e"*128)
        storage = dict(version=1, kind="palwPrunedStorage", isArchival=True, utxoIndex=True, pruningPoint=genesis)
        records = {}
        points = [e["point"] for e in events if "point" in e]
        for i in (1, 40, 41, 42, 64, 65, 66):
            p = points[i]
            key = f"boundary-{i:03d}"
            records[key] = [dict(peer=name, links=["a"] if pos else self.ids[1:], storage=storage,
                                 synced=True, sink=p["sink"]) for pos, name in enumerate(self.ids)]
            nodes = [dict(identity, peer=name, node=pos, storage=storage, sink=p["sink"], selectedDaa=p["daa"],
                          virtualDaa=p["virtual"]) for pos, name in enumerate(self.ids, 1)]
            checkpoint = dict(identity, block=p["sink"], daa=p["daa"], parent=p["parent"], blue=p["blue"],
                              parentStateRoot=p["parentRoot"], parentDaa=points[i-1]["daa"], utxoCommitment="e"*128)
            records[key+"-checkpoint"] = dict(nodes=nodes, checkpoint=checkpoint,
                money=dict(count=9, sompi=100, entriesSha256="d"*64),
                carriage=dict(parent=p["parent"], root=p["parentRoot"], bytes=1, sha256="f"*64))
        snapshots = {k: deepcopy(records["boundary-066-checkpoint"]) for k in ("stopped-mining", "reopened")}
        for record in snapshots.values():
            for node in record["nodes"]:
                node["nativeFence"] = dict(virtualDaa=66, activationDaa=64, armed=True)

        def verify():
            return verify_history(home, self.manifest, dict(heartbeat=records["boundary-066"]),
                                  snapshots, records.__getitem__, verify_phase)

        self.assertEqual(verify()["relayAttempts"], 1)
        connected.write_bytes(progress.canonical(dict(genesis=genesis, peers=self.ids, originMs=2)))
        with self.assertRaisesRegex(ValueError, "clock identity"):
            verify()
        connected.write_bytes(progress.canonical(dict(genesis=genesis, peers=self.ids, originMs=1)))
        intent.write_bytes(progress.canonical(dict(attempt, leaf="d")))
        with self.assertRaisesRegex(ValueError, "intent changed"):
            verify()
        intent.write_bytes(progress.canonical(attempt))
        for record in snapshots.values():
            record["carriage"]["sha256"] = "e"*64
        with self.assertRaisesRegex(ValueError, "committed state changed"):
            verify()

    def test_resume_requires_the_exact_interrupted_parent_clock_and_epochs(self):
        prefix = deepcopy(self.events[:130])
        start = prefix[-1]
        terminal = start["point"]
        terminal.update(virtual=63, sink="f"*128)
        for row in start["fences"]:
            row.update(virtualDaa=63, armed=False)
        stamp = start["requestedMs"]
        for _ in range(60):
            stamp += progress.HEARTBEAT_INTERVAL_MS
            prefix.append(dict(requestedMs=stamp, clockAcknowledged=4, permittedParent=terminal["sink"],
                               virtualDaa=63, whenNs=stamp*1_000_000))
        points, _, _, _ = history(prefix, self.manifest, self.ids, interrupted=True)
        self.assertEqual(points[-1], terminal)
        for changed in (prefix[:-1], prefix+[prefix[-1]], prefix[:-1]+[dict(prefix[-1], clockAcknowledged=3)]):
            with self.assertRaises(ValueError):
                history(changed, self.manifest, self.ids, interrupted=True)
        prior = dict(originMs=1, timestampMs=stamp, sha256="4"*64, epochs=[0]*4, terminal=terminal)
        tail = [dict(self.events[0], requestedMs=stamp, priorSha256=prior["sha256"]), dict(start, requestedMs=stamp)]
        parent = terminal
        for i in (64, 65, 66):
            stamp += progress.HEARTBEAT_INTERVAL_MS
            tail.append(dict(requestedMs=stamp, clockAcknowledged=4, permittedParent=parent["sink"],
                             virtualDaa=parent["virtual"], whenNs=stamp*1_000_000))
            event = deepcopy(self.events[2*i+1])
            event["point"].update(parent=parent["sink"], parents=[parent["sink"]], blue=i+1)
            tail.append(dict(event, requestedMs=stamp))
            parent = event["point"]
        tail.append(dict(self.events[-1], stoppedAt=parent, count=3, requestedMs=stamp))
        self.assertEqual(len(history(tail, self.manifest, self.ids, prior=prior)[0]), 4)
        for field, bad in (("originMs", 2), ("timestampMs", 1), ("epochs", [1]*4), ("sha256", "3"*64),
                           ("terminal", dict(terminal, timestamp=4))):
            with self.subTest(field=field), self.assertRaises(ValueError):
                history(tail, self.manifest, self.ids, prior=dict(prior, **{field:bad}))
