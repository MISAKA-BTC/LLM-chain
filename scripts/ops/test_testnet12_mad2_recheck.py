"""Model the installed successor, selected crossing child and following header on four hosts."""
from copy import deepcopy
from hashlib import sha256, sha3_512
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_cutover as fixture
import testnet12_mad2_recheck as op
import testnet12_mad2_recheck_worker as worker
import testnet12_mad2_running as running
from testnet12_mad2_owners import signing_point
from testnet12_mad2_bundle import SOURCE

scan = op.window.scan


def sha(raw):
    return sha256(raw.encode()).hexdigest()


class Recheck(TestCase):
    def setUp(self):
        f = fixture.Cutover()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.inputs = data = f.run_capture()
        self.enterContext(patch.object(op.window, "scan", scan))
        prior, release = data["pins"], data["release"]
        identity, stage = op.follow.check_inputs(data["original"], data["native"], prior["native"],
                                                data["profile"], prior["profile"])
        self.identity, self.stage = identity, stage
        self.models = [f"{i:0128x}" for i in range(1, 8)]
        anchor = stage["adoption_anchor"]
        child = dict(block="b"*128, parent=anchor["block"], palwCommitment=anchor["palw_state"],
                     daa=31002, blue=anchor["blue_score"]+1)
        self.cp = dict(identity, block="c"*128, parent=child["block"], parentDaa=child["daa"],
                       blue=child["blue"]+1, daa=31002, parentStateRoot="e"*128, palwCommitment="e"*128)
        history = dict(counts=dict(op.follow.gate.history_counts({}), boundary=1), phase="boundary_only",
                       stageId=sha3_512(op.follow.DOMAIN + op.follow.encoded(stage)).hexdigest())
        view = dict(history=history, parent=child, crossing=child, currentAuthority=None,
                    models={k: dict(miningAuthorized=False) for k in self.models})
        self.rows, self.services, self.channels = {}, {}, {}
        for u, port in op.PORTS.items():
            svc = deepcopy(data["ordinary_after"][u]["service"])
            svc["generationSha256"] = sha("new"+u)
            self.services[u] = dict(identity, unit=u, service=svc, activationDaa=stage["activation_daa"],
                                    sourceCommit=SOURCE, launcherSha256=data["launchers"][u],
                                    diagnosticOnly=True, activationAllowed=False, signingAuthorized=False,
                                    deploymentAuthorized=False, binarySha256=release["kaspad"],
                                    cliSha256=release["misaka"], seederSha256=release["misaka-dnsseeder"],
                                    nativeSha256=prior["native"], profileSha256=prior["profile"])
            peer = sha(svc["peer"])
            node = dict(identity, peer=svc["peer"], importEpoch=svc["importEpoch"])
            self.rows[u] = dict(scan=dict(block=self.cp["block"], daa=31002, virtual=31003, parents=[self.cp["block"]]),
                                open=[node, self.cp], confirm=dict(node, selectedDaa=31002, sink=self.cp["block"],
                                                                  virtualDaa=31003),
                                follow=dict(view=deepcopy(view), block=self.cp["block"], virtual=31003,
                                            epoch=svc["importEpoch"], peer=peer))
            channel = Mock(policy=op.digest(op.config(peer, port, identity, stage, self.models)), commit=f.operations)
            channel.read.side_effect = lambda action, block=None, unit=u: deepcopy(self.rows[unit][action])
            self.channels[u] = channel
        self.unit = f.first

    def collect(self, **opts):
        return running.collect(self.channels, self.models, lambda: deepcopy(self.services),
                               preconnected=True, **self.inputs, **opts)

    def rotate(self):
        for unit, row in self.services.items():
            peer = "restart-" + unit
            row["service"]["peer"] = peer
            self.rows[unit]["open"][0]["peer"] = peer
            self.rows[unit]["confirm"]["peer"] = peer
            self.rows[unit]["follow"]["peer"] = sha(peer)
            self.channels[unit].policy = op.digest(op.config(sha(peer), op.PORTS[unit], self.identity,
                                                              self.stage, self.models))
        return deepcopy(self.services)

    def test_restart_reader_reuses_channels_but_rechecks_service(self):
        from contextlib import nullcontext
        import testnet12_mad2_restart_reader as reader
        observed = self.rotate()
        sessions = {unit: ("ssh", unit) for unit in self.services}
        ops = self.channels[self.unit].commit
        self.enterContext(patch.object(reader, "restore", return_value=self.inputs))
        client = self.enterContext(patch.object(reader.transport, "Transport"))
        client.return_value.services.return_value = observed
        rpc = self.enterContext(patch.object(reader.rpc, "connect", return_value=nullcontext(self.channels)))
        service = self.enterContext(patch.object(reader.service, "connect",
                                                  return_value=nullcontext(lambda: deepcopy(self.services))))
        with reader.connect(sessions, ops, "archive", "pin", self.inputs["release"], self.models) as (stage, observe):
            self.assertEqual(signing_point(stage, observe())["tip"], self.cp["block"])
            self.assertEqual(observe()["matchedServices"], 4)
            self.services[self.unit]["service"]["peer"] = "changed"
            self.assertRaisesRegex(ValueError, "changed since restart", observe)
        self.assertEqual(rpc.call_args.args[2], service.call_args.args[2])
        client.return_value.services.assert_called_once_with("inspect")
        rpc.assert_called_once()
        service.assert_called_once()

    def test_restart_issuer_mode_and_evidence_pinned_before_connect(self):
        from contextlib import nullcontext
        import testnet12_mad2_restart_reader as reader
        observed = self.rotate()
        sessions = {unit: ("ssh", unit) for unit in self.services}
        args = sessions, self.channels[self.unit].commit, "archive", "pin", self.inputs["release"], self.models
        self.enterContext(patch.object(reader, "restore", return_value=self.inputs))
        client = self.enterContext(patch.object(reader.transport, "Transport"))
        client.return_value.services.return_value = observed
        rpc = self.enterContext(patch.object(reader.rpc, "connect", return_value=nullcontext(self.channels)))
        self.enterContext(patch.object(reader.service, "connect", return_value=nullcontext(lambda: deepcopy(self.services))))
        with self.assertRaisesRegex(ValueError, "require submission"), reader.connect_issuer(*args, model_change=("db", "vote")):
            pass
        rpc.assert_not_called()
        with reader.connect_issuer(*args) as (stage, observe, issuer):
            self.assertIs(issuer, self.channels[op.IBM])
            self.assertEqual(signing_point(stage, observe())["tip"], self.cp["block"])
            self.assertRaisesRegex(ValueError, "different enrollment", observe, submission={"other": True})
        self.assertEqual(rpc.call_args.kwargs, dict(registered=False, model_points=None))
        proof = dict(importEpoch=7, nested=dict(value=1))
        original = deepcopy(proof)
        points = self.enterContext(patch.object(reader.rpc, "model_points", return_value=["a"*128+":0"]))
        collect = self.enterContext(patch.object(reader.running, "collect"))
        with reader.connect_issuer(*args, submission=proof, model_change=("db", "vote")) as (_, observe, issuer):
            self.assertIs(issuer, self.channels[op.IBM])
            proof["nested"]["value"] = 2
            self.assertRaisesRegex(ValueError, "different enrollment", observe, submission=proof)
            self.assertRaisesRegex(ValueError, "different enrollment", observe, submission=None)
            collect.assert_not_called()
            observe()
            self.assertEqual(collect.call_args.kwargs["submission"], original)
            collect.call_args.kwargs["submission"]["nested"]["value"] = 3
            observe()
            self.assertEqual(collect.call_args.kwargs["submission"], original)
        points.assert_called_once_with("db", "vote")
        self.assertEqual(rpc.call_args.kwargs, dict(registered=True, model_points=points.return_value))

    def test_restart_pins_fresh_service_and_both_rpc_reads(self):
        observed = self.rotate()
        with self.assertRaisesRegex(ValueError, "wrong successor"):
            self.collect()
        result = self.collect(restart_observations=observed)
        self.assertEqual(result["matchedServices"], 4)
        self.assertEqual(signing_point(self.stage, result)["tip"], self.cp["block"])
        self.rows[self.unit]["follow"]["peer"] = "0"*64
        with self.assertRaisesRegex(ValueError, "different successor snapshot"):
            self.collect(restart_observations=observed)

    def test_restart_rejects_mixed_readers_and_changes(self):
        observed = self.rotate()
        other = next(u for u in observed if u != self.unit)
        svc = observed[self.unit]["service"]
        for change in (dict(peer=observed[other]["service"]["peer"]),
                       dict(peer=self.inputs["ordinary_after"][other]["service"]["peer"]),
                       dict(generationSha256=self.inputs["ordinary_after"][other]["service"]["generationSha256"]),
                       dict(jsonAndBorshOwned=False), dict(importEpoch=svc["importEpoch"]+1),
                       dict(appdirSha256="1"*64), dict(peer="later")):
            with patch.dict(svc, change), self.assertRaises(ValueError):
                self.collect(restart_observations=observed)
        self.channels[self.unit].policy = self.channels[other].policy
        with self.assertRaisesRegex(ValueError, "different successor policy"):
            self.collect(restart_observations=observed)

    def test_all_observations_are_fresh(self):
        for _ in range(2):
            report = self.collect()
            self.assertEqual(signing_point(self.stage, report)["tip"], self.cp["block"])
        for c in self.channels.values():
            self.assertEqual([call.args[0] for call in c.read.call_args_list],
                             ["scan","open","confirm","follow","open","confirm"] * 2)

    def test_no_registration_or_different_model(self):
        view = self.rows[self.unit]["follow"]["view"]
        for change in (dict(currentAuthority={}), dict(history=dict(view["history"], phase="registered")),
                       dict(models={}), dict(models={k: dict(miningAuthorized=True) for k in self.models})):
            with patch.dict(view, change), self.assertRaises(ValueError):
                self.collect()
        with self.assertRaises(ValueError):
            self.collect(submission=dict(importEpoch=0))

    def test_stale_host_or_stage_or_mixed_code(self):
        row = self.rows[self.unit]["follow"]
        for change in (dict(epoch=99), dict(peer="0"*64), dict(virtual=31004), dict(block="f"*128)):
            with patch.dict(row, change), self.assertRaises(ValueError):
                self.collect()
        for change in (dict(policy="a"*64), dict(commit="f"*40)):
            with patch.multiple(self.channels[self.unit], **change), self.assertRaises(ValueError):
                self.collect()

    def test_disagreeing_parent_between_hosts(self):
        self.rows[self.unit]["follow"]["view"]["parent"]["block"] = "d"*128
        with self.assertRaisesRegex(ValueError, "peer_views_differ"):
            self.collect()

    def test_controlled_reader_and_no_reuse(self):
        svc = self.services[self.unit]["service"]
        who = dict(self.identity, peer=svc["peer"], importEpoch=svc["importEpoch"])
        policy = op.config(sha(svc["peer"]), op.PORTS[self.unit], self.identity, self.stage, self.models)
        with patch.object(worker.window, "identity", return_value=who):
            reader = worker.Reader(Mock(), policy)
        row = self.rows[self.unit]
        reader.confirmed = (row["confirm"], self.cp)
        with patch.object(op.follow, "read_peer", return_value=row["follow"]["view"]):
            self.assertEqual(reader.read("follow", self.cp["block"]), row["follow"])
            with self.assertRaises(ValueError):
                reader.read("follow", self.cp["block"])
        with self.assertRaises(ValueError):
            op.config(sha(svc["peer"]), op.PORTS[self.unit], self.identity, None, self.models)
        with self.assertRaises(ValueError):
            op.transport.pack({}, {}, install=True, recheck=True)
