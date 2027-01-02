import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_model_admission_fleet import BASE, expected_ids, inspect_fleet, observer_ports, read_admission


def h(i):
    return f"{i:0128x}"


IDS = [h(i) for i in range(11, 17)] + [BASE]
MANIFEST = dict(network="devnet-1", genesis=h(1), consensusParamsId="12"*32, consensusScheduleId="34"*32)


class Peer:
    def __init__(self, index):
        self.index = index
        self.virtual = 28
        self.epoch = 1
        self.seen = []
        self.classes = [dict(classId=k, artifactRoot=h(i + 30), registeredDaa=i,
                             status="Active", isBaseClass=k == BASE) for i, k in enumerate(IDS)]
        self.responses = {}
        authority = dict(block=h(6), rosterMarker=h(7), policy=h(8), version=1)
        for i, model in enumerate(IDS + [""]):
            row = None
            if model:
                root = self.classes[i]["artifactRoot"]
                row = dict(model=model, authorized=True, miningAuthorized=True, stopped=False,
                           marketExists=True, selectedAllocationEpoch=2,
                           selectedEpochAllocation=dict(epoch=2, epochStartDaa=20, availableSompi=100,
                                                        weight="25", availableBlockUnits=None),
                           containerBinding=dict(containerRoot=h(120+i), boundDaa=20),
                           registeredTirInventoryRoot=root, effectiveAdmissionYes=True,
                           effectiveAdmissionAnchor=h(50+i), effectiveAdmissionBlock=h(60+i),
                           effectiveAdmissionOpening=dict(artifactRoot=root, registrationRef=h(80+i),
                                                          descriptor=h(90+i), kernelContract=h(100), generation=1),
                           effectiveAdmissionMarker=h(70+i),
                           effectiveAdmissionAuthority=authority,
                           latestProposal=dict(state="BFT_APPROVED", anchor=h(50+i), deadlineExclusive=45))
                if model == BASE:
                    row.update(registeredTirInventoryRoot=None, containerBinding=None, effectiveAdmissionYes=None,
                               effectiveAdmissionBlock=None, effectiveAdmissionAnchor=None, effectiveAdmissionMarker=None,
                               effectiveAdmissionOpening=None, effectiveAdmissionAuthority=None, latestProposal=None)
            self.responses[model] = dict(kind="palwMad2Admission", version=1, selectedBlock=h(2), selectedDaa=28,
                                         authorityEnrolled=True, authority=authority, commonAdmissionActive=True,
                                         nowDaa=29, model=row)

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId=str(self.index))
        if method == "getPalwNodeStatus":
            return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                        genesisHash=h(1), consensusParamsId="12"*32, consensusScheduleId="34"*32,
                        importSessionEpoch=self.epoch)
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=h(2), daaScore=28, blueScore=56, palwStateRoot=h(3),
                                               utxoCommitment=h(4)),
                                   verboseData=dict(hash=h(2), isChainBlock=True, selectedParentHash=h(5))))
        if method == "getPalwStateCarriage":
            return dict(available=True, offset=0, totalBytes=2000, header=dict(hash=h(2)),
                        parentHeader=dict(hash=h(5)), stateRoot=h(9))
        if method == "getBlockDagInfo":
            return dict(network="devnet-1", sink=h(2), virtualDaaScore=self.virtual)
        if method == "getPalwClasses":
            return dict(available=True, tipDaa=self.virtual, classes=self.classes)
        if method == "getPalwFenceSchedule" and params["view"] == "mad2-admission":
            key = params["key"]
            self.seen.append(key)
            value = self.responses[key]
            if callable(value):
                return value()
            return dict(available=True, found=True, nowDaa=value["nowDaa"], viewJson=json.dumps(value))
        raise AssertionError(method)


class FleetTests(unittest.TestCase):
    def test_parallel_pin_matches_serial_and_rejects_peer_drift(self):
        from concurrent.futures import ThreadPoolExecutor
        from paid_model_admission_fleet import pin, TipMoved
        peers = [Peer(i) for i in range(4)]
        expected = pin(peers, h(2), MANIFEST)
        with ThreadPoolExecutor(max_workers=4) as pool:
            result = pin(peers, h(2), MANIFEST, map_peers=pool.map)
            for key in ('nodes', 'checkpoint'):
                self.assertEqual(result[key], expected[key])
            call = peers[3].call
            responses = iter([h(2), h(8)])
            def moving(method, params=None):
                row = call(method, params)
                return dict(row, sink=next(responses)) if method == 'getBlockDagInfo' else row
            peers[3].call = moving
            with self.assertRaises(TipMoved):
                pin(peers, h(2), MANIFEST, map_peers=pool.map)

    def setUp(self):
        self.peers = [Peer(i) for i in range(4)]

    def inspect(self):
        return inspect_fleet(self.peers, h(2), IDS, MANIFEST)

    def test_only_valid_nonselected_header_is_a_retryable_cut(self):
        from paid_model_admission_fleet import pin, TipMoved
        read = self.peers[0].call

        def changed(method, params=None):
            reply = read(method, params)
            if method == 'getBlock':
                block = reply['block']
                block['verboseData'].update(dict(isChainBlock=False) | verbose)
                block['header'].update(header)
            return reply

        self.peers[0].call = changed
        header, verbose = {}, {}
        with self.assertRaises(TipMoved):
            pin(self.peers, h(2), MANIFEST)
        for header, verbose in [({}, dict(isChainBlock=0)), ({}, dict(isChainBlock=None)),
                                (dict(hash=h(3)), {}), ({}, dict(hash=h(4))),
                                (dict(daaScore=True), {}), (dict(blueScore=-1), {}),
                                (dict(utxoCommitment=''), {}), ({}, dict(selectedParentHash=None))]:
            with self.subTest(header=header, verbose=verbose), self.assertRaises(ValueError) as err:
                pin(self.peers, h(2), MANIFEST)
            self.assertNotIsInstance(err.exception, TipMoved)

    def test_only_moved_cut_is_classified_for_worker_retry(self):
        from paid_autonomous_four import confirm_decisions
        from paid_model_admission_fleet import TipMoved
        pin = dict(MANIFEST, modelDecisions={IDS[0]: h(60)}, requireSelectedEconomics=True)
        row = self.peers[2].responses[IDS[0]]
        row['selectedBlock'] = h(3)
        with self.assertRaises(TipMoved):
            confirm_decisions(self.peers, h(2), pin)
        row['selectedBlock'] = h(2)
        row['model']['miningAuthorized'] = False
        with self.assertRaises(ValueError) as error:
            confirm_decisions(self.peers, h(2), pin)
        self.assertNotIsInstance(error.exception, TipMoved)

    def test_worker_start_checks_accepted_block_and_every_peer(self):
        from paid_autonomous_four import confirm_decisions
        pin = dict(MANIFEST, modelDecisions={m: h(60+i) for i, m in enumerate(IDS[:-1])},
                   fleetRoots={m: h(30+i) for i, m in enumerate(IDS)})
        self.assertEqual(len(confirm_decisions(self.peers, h(2), pin)['models']), 6)
        row = self.peers[-1].responses[IDS[2]]['model']
        for field, wrong in [('effectiveAdmissionBlock', row['effectiveAdmissionAnchor']),
                             ('containerBinding', None), ('effectiveAdmissionYes', False), ('stopped', True),
                             ('miningAuthorized', False), ('registeredTirInventoryRoot', h(889))]:
            old, row[field] = row[field], wrong
            with self.subTest(field=field), self.assertRaises(ValueError):
                confirm_decisions(self.peers, h(2), pin)
            row[field] = old
        pin['fleetRoots'][IDS[1]] = h(1001)
        with self.assertRaises(ValueError):
            confirm_decisions(self.peers, h(2), pin)

    def test_only_explicit_unrolled_empty_epoch_can_explain_missing_model_row(self):
        from paid_autonomous_four import confirm_decisions
        pin = dict(MANIFEST, modelDecisions={IDS[1]: h(61)}, requireSelectedEconomics=True)
        rows = [p.responses[IDS[1]]['model'] for p in self.peers]
        for row in rows:
            row.update(selectedEpochAllocation=None, selectedAllocationEpoch=0, nextAllocationBoundaryDaa=731,
                       selectedAllocationBootstrap=dict(epoch=0, epochStartDaa=11, untilExclusive=731, sumA='0'))
        report = confirm_decisions(self.peers, h(2), pin)
        self.assertIsNone(report['models'][IDS[1]][1]['model']['selectedEpochAllocation'])
        for k,value in [('sumA','1'), ('sumA',0), ('epoch',1), ('epochStartDaa',29), ('untilExclusive',29)]:
            before = rows[-1]['selectedAllocationBootstrap']
            rows[-1]['selectedAllocationBootstrap'] = dict(before,**{k:value})
            with self.subTest(key=k), self.assertRaisesRegex(ValueError,'invalid_allocation_bootstrap'):
                confirm_decisions(self.peers, h(2), pin)
            rows[-1]['selectedAllocationBootstrap'] = before
        rows[-1]['selectedAllocationBootstrap'] = None
        with self.assertRaisesRegex(ValueError,'allocation_unconfirmed'):
            confirm_decisions(self.peers,h(2),pin)

    def test_all_peers_must_observe_selected_model_allocation_and_market_before_fleet_start(self):
        from paid_autonomous_four import confirm_decisions
        pin = dict(MANIFEST, modelDecisions={m: h(60+i) for i, m in enumerate(IDS[:-1])},
                   fleetRoots={m: h(30+i) for i, m in enumerate(IDS)})
        rows = [p.responses[IDS[1]]['model'] for p in self.peers]
        original = rows[0]['selectedEpochAllocation']
        for key, value in [('marketExists', False), ('marketExists', 1), ('selectedAllocationEpoch', 3),
                           ('selectedEpochAllocation', None), ('selectedEpochAllocation', dict(original, epochStartDaa=29)),
                           ('selectedEpochAllocation', dict(original, availableSompi=False))]:
            old = rows[0][key]
            for row in rows:
                row[key] = value
            with self.subTest(key=key, value=value), self.assertRaisesRegex(ValueError, 'fleet model'):
                confirm_decisions(self.peers, h(2), pin)
            for row in rows:
                row[key] = old
        rows[-1]['selectedEpochAllocation'] = dict(original, availableSompi=90)
        with self.assertRaisesRegex(ValueError, 'different model views'):
            confirm_decisions(self.peers, h(2), pin)
        for row in rows:
            del row['selectedEpochAllocation']
        # Archived admission-only checks retain their original scope.
        self.assertTrue(self.inspect()['complete'])
        self.assertEqual(self.inspect()['recoveryExecution'], 'not_checked')
        with self.assertRaisesRegex(ValueError, 'allocation_unconfirmed'):
            confirm_decisions(self.peers, h(2), pin)

    def test_single_timed_run_checks_market_before_start(self):
        from paid_autonomous_four import confirm_decisions
        pin = dict(MANIFEST, modelDecisions={IDS[0]: h(60)}, requireSelectedEconomics=True)
        self.assertEqual(len(confirm_decisions(self.peers, h(2), pin)['models']), 1)
        self.peers[-1].responses[IDS[0]]['model']['marketExists'] = False
        with self.assertRaisesRegex(ValueError, 'market_unconfirmed'):
            confirm_decisions(self.peers, h(2), pin)

    def test_fleet_award_check_rechecks_all_historical_tips(self):
        from paid_autonomous_four import current_reviews
        from unittest.mock import patch
        nodes = [dict(ports=dict(json=i)) for i in range(4)]
        def peer(port, timeout):
            p = self.peers[port]
            p.close = lambda: None
            return p
        reviews = {k: dict(peers=[dict(node=str(i)) for i in range(4)],
                           evidence=dict(genesis=h(1), tip=h(2), tipRoot=h(3))) for k in IDS[:-1]}
        with patch('paid_autonomous_four.WsRpc', side_effect=peer):
            summary = current_reviews(nodes, reviews)
            self.assertFalse(summary['qualification'])
            self.assertEqual(summary['settlement'], 'NOT_CHECKED')
            reviews[IDS[0]]['evidence']['tipRoot'] = h(55)
            with self.assertRaises(ValueError):
                current_reviews(nodes, reviews)

    def test_seven_with_distinct_selected_virtual_and_intake_clocks(self):
        for p in self.peers:
            p.responses[IDS[0]]["model"]["latestProposal"] = dict(
                state="VOTING", anchor=h(200), deadlineExclusive=55)
        result = self.inspect()
        self.assertTrue(result["complete"])
        self.assertTrue(result["allSevenRegistered"])
        self.assertTrue(result["allSixAuthorized"])
        self.assertEqual(result["paidAdmissionCount"], 6)
        self.assertEqual(result["routes"]["recovery_only"], [BASE])
        self.assertFalse(result["models"][BASE]["authorizationConfirmed"])
        self.assertEqual(result["point"], dict(block=h(2), daa=28, virtualDaa=28, nowDaa=29))
        self.assertEqual(result["models"][IDS[0]]["admission"]["model"]["latestProposal"]["state"], "VOTING")
        for p in self.peers:
            p.virtual = 33
            for row in p.responses.values():
                row["nowDaa"] = 33
        self.assertTrue(self.inspect()["complete"])

    def test_wrong_count_duplicate_or_invalid_rejected_before_rpc(self):
        for ids in (IDS[:-1], IDS + [h(80)], IDS[:-1] + [IDS[0]], IDS[:-1] + [h(0)],
                    IDS[:-1] + ["xyz"], IDS[:-1] + [h(24)]):
            with self.assertRaises(ValueError):
                expected_ids(ids)

    def test_missing_null_false_and_non_boolean_are_distinct(self):
        for p in self.peers:
            rows = [p.responses[k]["model"] for k in IDS]
            del rows[0]["effectiveAdmissionYes"]
            rows[1].update(effectiveAdmissionYes=None, effectiveAdmissionBlock=None, effectiveAdmissionAnchor=None,
                           effectiveAdmissionOpening=None, effectiveAdmissionMarker=None, effectiveAdmissionAuthority=None)
            rows[2]["effectiveAdmissionYes"] = False
            rows[3]["miningAuthorized"] = False
            rows[4]["miningAuthorized"] = 1
            p.classes.pop(5)
        result = self.inspect()
        self.assertFalse(result["complete"])
        self.assertEqual(result["registeredCount"], 6)
        self.assertEqual(result["paidAdmissionCount"], 0)
        self.assertEqual([result["models"][k]["status"] for k in IDS], [
            "unknown", "no_effective_vote", "effective_no", "not_authorized", "unknown", "missing_class", "recovery_only"])

    def test_individual_read_errors_do_not_stop_remaining_models(self):
        def timeout():
            raise TimeoutError("unavailable")

        for p in self.peers:
            p.responses[IDS[0]] = timeout
            p.responses[IDS[1]] = lambda: dict(available=False, found=False)
            p.responses[IDS[2]] = lambda: dict(available=True, found=False)
            p.responses[IDS[3]]["model"]["model"] = IDS[0]
            p.responses[IDS[4]]["selectedBlock"] = h(44)
            p.responses[IDS[5]]["nowDaa"] = 28
        result = self.inspect()
        self.assertEqual([result["models"][k]["status"] for k in IDS], [
            "rpc_error", "unavailable", "not_found", "model_mismatch", "point_mismatch", "point_mismatch", "recovery_only"])
        self.assertTrue(all(p.seen == ["", *IDS] for p in self.peers))

    def test_wrong_class_and_peer_disagreement(self):
        self.peers[0].responses[IDS[0]]["model"]["effectiveAdmissionMarker"] = h(303)
        for p in self.peers:
            p.classes[1]["artifactRoot"] = h(304)
            p.classes.append(p.classes[2])
            p.responses[IDS[3]]["model"]["effectiveAdmissionOpening"]["artifactRoot"] = h(305)
            p.responses[IDS[4]]["authority"] = dict(p.responses[""]["authority"], block=h(306))
            p.classes[5]["status"] = "Frozen { since_daa: 26 }"
        result = self.inspect()
        self.assertEqual([result["models"][k]["status"] for k in IDS], [
            "peer_mismatch", "registration_mismatch", "duplicate_class", "opening_mismatch",
            "committee_mismatch", "authorized", "recovery_only"])
        self.assertFalse(result["models"][IDS[5]]["paidAdmissionConfirmed"])
        self.assertEqual(len(result["models"][IDS[0]]["byPeer"]), 4)

    def test_registration_authorization_and_tir_are_separate(self):
        for p in self.peers:
            for i in (0, 2, 4):
                p.responses[IDS[i]]["model"].update(registeredTirInventoryRoot=None, containerBinding=None)
            for i in (3, 5):
                p.responses[IDS[i]]["model"]["containerBinding"] = None
            p.responses[BASE]["model"].update(authorized=False, miningAuthorized=False)
        result = self.inspect()
        self.assertTrue(result["allSevenRegistered"])
        self.assertTrue(result["allSixAuthorized"])
        self.assertEqual(result["routes"]["non_tir"], IDS[0:6:2])
        self.assertEqual(result["routes"]["tir_unbound"], [IDS[3], IDS[5]])
        self.assertEqual(result["boundTirCount"], 1)
        self.assertEqual(result["paidAdmissionCount"], 1)
        self.assertFalse(result["complete"])

    def test_root_mismatch_and_mislabelled_base_are_local(self):
        self.peers[1].classes[1]["artifactRoot"] = h(310)
        self.peers[2].classes[3]["classId"] = h(311)
        for p in self.peers:
            p.classes[-1]["isBaseClass"] = False
        result = self.inspect()
        self.assertEqual(result["registeredCount"], 4)
        self.assertEqual(result["models"][BASE]["status"], "base_mismatch")
        self.assertEqual(result["models"][IDS[1]]["status"], "peer_mismatch")
        self.assertEqual(result["models"][IDS[3]]["status"], "peer_mismatch")
        self.assertEqual(result["paidAdmissionCount"], 4)

    def test_missing_activation_cannot_be_inferred_from_other_positive_fields(self):
        for p in self.peers:
            for doc in p.responses.values():
                del doc["commonAdmissionActive"]
        result = self.inspect()
        self.assertEqual(result["models"][IDS[0]]["status"], "activation_unknown")
        self.assertEqual(result["authorizedNonBaseCount"], 0)
        self.assertEqual(result["boundTirCount"], 6)
        self.assertTrue(result["allSevenRegistered"])
        self.assertFalse(result["complete"])

    def test_base_observation_required_even_when_all_six_authorized(self):
        for failure in ("point_mismatch", "peer_mismatch", "missing_model", "not_found"):
            with self.subTest(failure=failure):
                peers = [Peer(i) for i in range(4)]
                for peer in peers:
                    if failure == "point_mismatch":
                        peer.responses[BASE]["selectedBlock"] = h(310)
                    elif failure == "peer_mismatch":
                        peer.responses[BASE]["model"]["authorized"] = peer.index == 0
                    elif failure == "missing_model":
                        peer.responses[BASE]["model"] = None
                    else:
                        peer.responses[BASE] = lambda: dict(available=True, found=False)
                result = inspect_fleet(peers, h(2), IDS, MANIFEST)
                self.assertTrue(result["allSixPaidAdmissions"])
                self.assertTrue(result["allSevenRegistered"])
                self.assertEqual(result["models"][BASE]["status"], failure)
                self.assertFalse(result["recoveryBaseObserved"])
                self.assertFalse(result["complete"])

    def test_effective_opening_requires_complete_typed_fields(self):
        for key, value in (("artifactRoot", None), ("registrationRef", h(0)), ("descriptor", 1),
                           ("kernelContract", "abc"), ("generation", True), ("generation", 0),
                           ("generation", 2**64), ("generation", "1")):
            with self.subTest(key=key, value=value):
                peers = [Peer(i) for i in range(4)]
                for peer in peers:
                    opening = peer.responses[IDS[0]]["model"]["effectiveAdmissionOpening"]
                    opening[key] = value
                    peer.responses[IDS[1]]["model"]["effectiveAdmissionOpening"] = dict(artifactRoot=h(31))
                result = inspect_fleet(peers, h(2), IDS, MANIFEST)
                self.assertEqual(result["paidAdmissionCount"], 4)
                self.assertEqual(result["models"][IDS[0]]["status"], "unknown")
                self.assertEqual(result["models"][IDS[1]]["status"], "unknown")
                self.assertEqual(result["hex64Compatibility"], "not_checked")
                self.assertFalse(result["complete"])

    def test_fleet_resolves_only_the_pinned_genesis_opening_on_every_peer(self):
        from w15_fixture import catalog
        peers = [Peer(i) for i in range(8)]
        initial = catalog()
        for peer in peers:
            for i,r in enumerate(initial):
                row = peer.responses[IDS[i]]["model"]
                peer.classes[i].update(classId=r["model"],artifactRoot=r["artifact"],registeredDaa=0)
                peer.responses[r["model"]] = peer.responses.pop(IDS[i])
                row.update(model=r["model"], registeredTirInventoryRoot=r["artifact"],
                           containerBinding=dict(containerRoot=r["container"], boundDaa=0),
                           genesisMarket=True, effectiveAdmissionYes=None, effectiveAdmissionAnchor=None,
                           effectiveAdmissionBlock=None, effectiveAdmissionOpening=None, effectiveAdmissionMarker=None,
                           effectiveAdmissionAuthority=None, latestProposal=None)
        manifest = dict(MANIFEST, genesisModels=initial)
        ids = [r["model"] for r in initial]+[BASE]
        with self.assertRaises(ValueError):
            inspect_fleet(peers, h(2), ids, MANIFEST)
        report = inspect_fleet(peers, h(2), ids, manifest)
        self.assertTrue(report["complete"] and report["allFivePaidAdmissions"])
        self.assertFalse(report["allSixPaidAdmissions"])
        model = ids[0]
        self.assertEqual(report["models"][model]["admission"]["model"]["genesisReference"], initial[0]["acceptedModel"])
        initial[0]["boundAtGenesis"] = True
        for peer in peers:
            for doc in peer.responses.values():
                doc.update(authorityEnrolled=False, authority=None)
        report = inspect_fleet(peers, h(2), ids, manifest)
        self.assertEqual(report["paidAdmissionCount"], 5)
        binding = peers[-1].responses[model]["model"]["containerBinding"]
        binding["boundDaa"] = 1
        with self.assertRaisesRegex(ValueError, "wrong selected genesis model"):
            inspect_fleet(peers, h(2), ids, manifest)
        binding.update(boundDaa=0, containerRoot=h(121))
        with self.assertRaisesRegex(ValueError, "wrong selected genesis model"):
            inspect_fleet(peers, h(2), ids, manifest)

    def test_eight_all_read_and_inference_separate(self):
        peers = [Peer(i) for i in range(8)]
        peers[-1].epoch += 1
        result = inspect_fleet(peers, h(2), IDS, MANIFEST)
        self.assertTrue(result["complete"])
        self.assertEqual(result["observerCount"], 8)
        self.assertEqual(result["paidExecution"], "not_checked")
        self.assertEqual(result["settlement"], "not_checked")
        for peer in peers:
            self.assertEqual(peer.seen, [""] + IDS)

    def test_eight_cross_group_mismatch(self):
        for case in ("identity", "virtual", "import", "header"):
            with self.subTest(case=case):
                peers = [Peer(i) for i in range(8)]
                if case == "identity":
                    peers[-1].index = 0
                elif case == "virtual":
                    for peer in peers[4:]:
                        peer.virtual += 1
                elif case == "import":
                    def changing():
                        peers[-1].epoch += 1
                        return {}
                    peers[-1].responses[IDS[3]] = changing
                else:
                    for peer in peers[4:]:
                        def other(method, params=None, call=peer.call):
                            row = call(method, params)
                            if method == "getBlock":
                                row["block"]["header"]["blueScore"] += 1
                            return row
                        peer.call = other
                with self.assertRaises(ValueError):
                    inspect_fleet(peers, h(2), IDS, MANIFEST)

    def test_no_union_of_partial_model_sets(self):
        peers = [Peer(i) for i in range(8)]
        peers[-1].classes.pop(0)
        peers[0].responses[IDS[1]]["model"]["containerBinding"] = None
        result = inspect_fleet(peers, h(2), IDS, MANIFEST)
        self.assertFalse(result["complete"])
        self.assertEqual(result["registeredCount"], 6)
        self.assertEqual(result["paidAdmissionCount"], 4)

    def test_four_or_first_four_of_eight_local_nodes(self):
        with tempfile.TemporaryDirectory() as tmp:
            nodes = []
            for i in range(8):
                path = Path(tmp) / str(i)
                path.mkdir()
                nodes.append(dict(ports=dict(json=21000+i), argv=[f"--appdir={path}"]))
            for count in (4, 8):
                self.assertEqual(observer_ports(nodes[:count]), list(range(21000, 21004)))
            with self.assertRaises(ValueError):
                observer_ports(nodes[:5])
            self.assertEqual(observer_ports(nodes, eight=True), list(range(21000, 21008)))
            with self.assertRaises(ValueError):
                observer_ports(nodes[:4], eight=True)
            nodes[-1]["argv"] = nodes[0]["argv"]
            with self.assertRaises(ValueError):
                observer_ports(nodes, eight=True)
            nodes[-1]["ports"]["json"] = 21000
            with self.assertRaises(ValueError):
                observer_ports(nodes)

    @unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "optional historical four-peer observation")
    def test_roles92_four_old_views_without_activation(self):
        raw = (Path(os.environ["T12_EPOCH_ROOT"]) / "fence-1235/roles92/live.json").read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(), "6d006905070959d9b7c5ab50dbc7d1648d186dde0157299e98509df8da40b70a")
        capture = json.loads(raw)
        self.assertEqual(set(capture), set("abcd"))
        point = dict(block=capture["a"]["first"]["sink"], daa=30757, nowDaa=30758)
        previous = None
        for i, node in enumerate(capture.values()):
            ids = expected_ids(sorted(node["admission"]))
            peer = Peer(i)
            peer.responses = {key: reply["data"] for key, reply in node["admission"].items()}
            peer.responses[""] = node["governance"]["data"]
            rows = {key: read_admission(peer, key, point) for key in ["", *ids]}
            self.assertTrue(all(row["commonAdmissionActive"] is None and not row["authorityEnrolled"]
                                for row in rows.values()))
            self.assertTrue(all(rows[k]["model"]["effectiveAdmissionYes"] is None
                                and rows[k]["model"]["miningAuthorized"] is False for k in ids))
            self.assertEqual([k[:8] for k in ids if rows[k]["model"]["registeredTirInventoryRoot"]],
                             ["7a2616b4", "b4a2ba78", "f7e45711"])
            self.assertEqual([k[:8] for k in ids if rows[k]["model"]["containerBinding"]], ["7a2616b4"])
            if previous is not None:
                self.assertEqual(rows, previous)
            previous = rows

    def test_import_generation_change_invalidates_whole_observation(self):
        def changed():
            self.peers[0].epoch += 1
            return dict(available=False, found=False)
        self.peers[0].responses[IDS[-1]] = changed
        with self.assertRaisesRegex(ValueError, "generation changed"):
            self.inspect()


if __name__ == "__main__":
    unittest.main()
