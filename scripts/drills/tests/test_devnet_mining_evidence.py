"""Synthetic observer records only. No devnet operation."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import devnet_mining_evidence as mining
from test_tb1_selected_series import h, history


class MiningEvidence(unittest.TestCase):
    def put(self, name, value):
        path = self.root / name
        path.parent.mkdir(exist_ok=True)
        raw = value if type(value) is bytes else json.dumps(value).encode()
        path.write_bytes(raw)
        return sha256(raw).hexdigest()

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.ledger = self.root / "ledger.json"
        self.peers = [str(i) for i in range(8)]
        plan = dict(clock=dict(mode="wall"), session="trial", sourceCommit="a"*40, genesis=h(1),
                    consensusParamsId="d"*64, consensusScheduleId="e"*64, workers=[{}, {}],
                    nodeBinary=dict(sha256="b"*64), firstPaidFinal=dict(selectedSeries=True))
        self.data = dict(session="trial", commit="a"*40, binarySha256="b"*64, profile="trial",
                         launchSha256=self.put("launch.json", plan))
        self.put("ledger.json", self.data)
        self.pair = dict(scope="two isolated paid Finals", qualification=False, workerStart=h(101),
                         claims=[], fleets=[], reports=[], launchSha256=self.data["launchSha256"],
                         selector=f"eligible-after:{h(61)}:{h(2)}:4")
        self.reports = {}
        for i, folder in ((1, "first-paid-final"), (5, "second-paid-final")):
            report = history(i)
            final = report["final"]
            chain = dict(genesis=h(1), params="d"*64, schedule="e"*64)
            child = h(100+i)
            block = final["finalBlock"]
            daa = 100*i
            point = dict(chain, parent=block, block=child, parentStateRoot=h(200+i), parentDaa=daa,
                         palwCommitment=h(300+i), daa=daa+1, blue=daa+7)
            nodes = [dict(chain, peer=p, importEpoch=1, selectedDaa=daa+1) for p in self.peers]
            self.pair["fleets"].append(dict(checkpoint=deepcopy(point), nodes=deepcopy(nodes)))
            self.pair["claims"].append(final["claim"])
            g14 = dict(actor=h(401), producerActor=h(402), executorActor=h(402),
                       block=h(420+i), duty=h(430+i), daa=daa-1)
            final.update(chain, ordinaryPaidFinal=True, committingChild=child, committedRoot=point["palwCommitment"],
                         point=block, g14Approval=g14, actor=g14["actor"], duty=g14["duty"], approvalBlock=g14["block"],
                         deadline=daa, daa=daa, finalDaa=daa, court="ReplayVerified")
            if i == 5:
                final.update(court="PostFinalNotice", postFinal=dict(noticeWidthDaa=7, noticeUntilDaa=daa+7,
                                                                    minerLiabilitySompi=4, panelLiabilitySompi=8))
            final["winner"].update(closeDaa=daa-3, originalDaa=daa-2)
            state = self.put(folder + "/final-state.borsh", bytes([i]))
            replay = dict(actor=g14["actor"], claim=final["claim"], duty=g14["duty"], approvalBlock=g14["block"],
                          matchingPositions=60, matchingRoots=4, producerJournalSha256="6"*64, replayJournalSha256="7"*64)
            report.update(scope="isolated paid Final only", workerReplay=replay,
                          fleet=dict(checkpoint=point, nodes=nodes[:4]),
                          carriage=dict(bytes=1, sha256=state, root=point["parentStateRoot"], parent=block))
            self.reports[folder] = report

    def close(self, **kw):
        self.pair["reports"] = [self.put(folder + "/report.json", doc) for folder, doc in self.reports.items()]
        self.put(mining.PAIR, self.pair)
        mining.save_close(self.ledger, **dict(dict(completed=True, node_exits=[0]*8, worker_exits=[0, 0], reader_exit=0), **kw))

    def observation(self):
        return mining.a05(self.root, self.data, self.peers)

    def test_checked_pair_retains_sources_but_cannot_qualify(self):
        self.close()
        doc = self.observation()
        self.assertEqual(doc["status"], "PARTIAL")
        self.assertEqual(len(doc["sources"]), 8)
        for pin in doc["sources"]:
            self.assertEqual(sha256((self.root/pin["path"]).read_bytes()).hexdigest(), pin["sha256"])
        self.assertEqual(doc["finals"][1]["previousFinal"], doc["finals"][0]["finalBlock"])
        self.assertEqual(set(doc["finals"][1]["peers"]), set(self.peers))
        self.assertNotIn("manualIntervention", doc)
        with self.assertRaises(FileExistsError):
            self.close()

    def test_missing_observation_or_shutdown(self):
        self.assertEqual(self.observation()["status"], "BLOCKED")
        mining.save_close(self.ledger, completed=False, node_exits=[0]*8, worker_exits=[-15], reader_exit=None)
        self.assertEqual(self.observation()["status"], "PARTIAL")
        self.assertNotIn("finals", self.observation())

    def test_direct_intake_survives_interruption_before_second_claim(self):
        from unittest.mock import patch
        import devnet_genesis_service as direct
        from test_tb1_selected_series import direct_history
        plan = json.loads((self.root/'launch.json').read_bytes())
        plan['directService'] = {}
        self.data.update(directGenesis=h(1),launchSha256=self.put('launch.json',plan))
        binding = dict(genesis=h(1),launchSha256=self.data['launchSha256'],
                       ledgerSha256=self.put('ledger.json',self.data))
        start,resident,history = direct_history(binding)
        scope = history['scope']
        first,second = direct.native_series(history,start,resident,scope,self.peers,2)
        body = history['selected']
        del body['claims'][second['claim']]
        body['cycles'][1].update(exec=None,certificates=[])
        body['cycles'][1]['offers'][0].update(phase=dict(kind='queued'),originalFeePaid=None)
        for record in history['observers'].values():
            record.update(selectedSha256=direct.native_digest(body))
        self.put(direct.START,start)
        self.put(direct.RESIDENT,resident)
        self.put(direct.INTAKE,history)
        self.put('first-selected.json',dict(launchSha256=self.data['launchSha256'],workerStart=scope['baseline'],
                 qualification=False,claim=first['claim'],finalBlock=first['finalBlock'],
                 reportSha256=self.put('first-paid-final/report.json',history)))
        mining.save_close(self.ledger,completed=False,node_exits=[0]*8,worker_exits=[-15],reader_exit=-15)
        with patch('tb1_selected_series.direct_targets',return_value=scope):
            result = self.observation()
            self.assertEqual(result['status'],'PARTIAL',result['result'])
            self.assertEqual(result['secondJob']['job'],second['job'])
            self.assertNotIn('finals',result)
            self.put(direct.INTAKE,{})
            self.assertEqual(self.observation()['status'],'FAIL')

    def test_interrupted_worker_is_not_clean(self):
        self.close(worker_exits=[0, -15])
        self.assertIn("正常終了を未確認", self.observation()["result"])

    def test_missing_eighth_observer_is_partial(self):
        self.pair["fleets"][0]["nodes"].pop()
        self.close()
        self.assertEqual(self.observation()["status"], "PARTIAL")
        self.assertNotIn("finals", self.observation())

    def test_reject_other_import_even_outside_reader_subset(self):
        self.pair["fleets"][1]["nodes"][7]["importEpoch"] += 1
        self.close()
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_changed_checkpoint_even_if_report_unchanged(self):
        self.pair["fleets"][0]["checkpoint"]["parent"] = h(992)
        self.close()
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_changed_saved_state(self):
        self.close()
        self.put("first-paid-final/final-state.borsh", b"x")
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_changed_report(self):
        self.close()
        self.put("second-paid-final/report.json", {})
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_changed_pair(self):
        self.close()
        self.put(mining.PAIR, dict(self.pair, workerStart=h(999)))
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_missing_court(self):
        self.reports["first-paid-final"]["final"].pop("court")
        self.close()
        self.assertEqual(self.observation()["status"], "PARTIAL")
        self.assertNotIn("finals", self.observation())

    def test_reject_changed_notice(self):
        self.reports["second-paid-final"]["final"]["postFinal"]["noticeUntilDaa"] += 1
        self.close()
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_g14_producer(self):
        final = self.reports["first-paid-final"]["final"]
        final["g14Approval"]["producerActor"] = final["actor"]
        self.close()
        self.assertEqual(self.observation()["status"], "FAIL")

    def test_reject_wrong_predecessor(self):
        self.pair["selector"] = "successor-of:" + h(61)
        self.close()
        self.assertEqual(self.observation()["status"], "FAIL")
