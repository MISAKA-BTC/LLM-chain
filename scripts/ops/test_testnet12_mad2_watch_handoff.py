"""No real services or keys. Keep the four original peer assignments during a profile change."""
from copy import deepcopy
from hashlib import sha256, sha3_512
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_receipt as receipt
import testnet12_mad2_watch_handoff as h
import testnet12_mad2_watch_probe as probe
from testnet12_mad2_follow import DOMAIN, encoded


class Handoff(TestCase):
    def setUp(self):
        f = receipt.RegistrationReceipt()
        f.setUp()
        self.stage = f.stage
        original = h.gate.IDENTITY
        identity = dict(original, params="a1"*32, schedule="a2"*32)
        authority, _, _ = h.roster(h.SERVICE_SEATS.read_bytes())
        models = [f"{n+1:0128x}" for n in range(7)]
        views = {m: dict(modelViewSha256=sha256(m.encode()).hexdigest(), miningAuthorized=False) for m in models}
        nodes, services = [], {}
        self.prior, self.samples = {}, {}
        for slot, host in enumerate(h.HOSTS):
            peer = sha256(host.encode()).hexdigest()
            unit = h.UNITS[host]
            self.prior[host] = dict(slot=slot, peer=peer, params=original["params"], schedule=original["schedule"],
                                    models=models, **authority)
            self.samples[host] = dict(slot=slot, peer=peer, params=identity["params"], schedule=identity["schedule"],
                                      block=f.child["block"], daa=f.child["daa"], epoch=slot, virtual=32002,
                                      authority=None, models={m: dict(v, voting=None) for m, v in views.items()})
            nodes.append(dict(selectedDaa=f.child["daa"], virtualDaa=32002, sink=f.child["block"], importEpoch=slot, peer=host))
            services[unit] = dict(unit=unit, activationDaa=32000, service=dict(peer=host, importEpoch=slot),
                                  signingAuthorized=False, sourceCommit=h.SOURCE, **identity)
        header = dict(f.child, parentDaa=f.parent["daa"], **identity)
        cut = dict(nodes=nodes, checkpoint=header)
        edge = dict(f.parent, parent="01"*64, palwCommitment="02"*64)
        self.live = dict(before=cut, after=deepcopy(cut), matchedServices=4, matchingPeers=4,
                         currentAuthority=None, models=views, serviceObservations=services, parent=edge,
                         crossing=deepcopy(edge), history=dict(phase="boundary_only",
                             counts=dict(h.gate.history_counts({}), boundary=1),
                             stageId=sha3_512(DOMAIN + encoded(self.stage)).hexdigest()))

    def verify(self):
        return h.verify(self.stage, self.live, self.prior, self.samples)

    def test_exact_successor_and_full_model_digest(self):
        self.assertFalse(self.verify()["signingAuthorized"])
        configs = h.successor(self.stage, self.live, self.prior)
        for slot, host in enumerate(h.HOSTS):
            self.assertEqual(configs[host], dict(self.prior[host], params="a1"*32, schedule="a2"*32,
                                                  importEpoch=slot, activationDaa=32000))
        row = next(iter(self.samples["seat7"]["models"].values()))
        row["modelViewSha256"] = "b3"*32
        self.assertRaisesRegex(ValueError, "inconsistent", self.verify)

    def test_rebind_authenticated_restart(self):
        ordinary, launchers = {}, {}
        release = dict(kaspad="aa"*32, misaka="bb"*32, **{"misaka-dnsseeder": "cc"*32})
        for slot, host in enumerate(h.HOSTS):
            unit = h.UNITS[host]
            row = self.live["serviceObservations"][unit]
            launchers[unit] = "dd"*32
            row.update(launcherSha256=launchers[unit], binarySha256="aa"*32, cliSha256="bb"*32,
                       seederSha256="cc"*32, diagnosticOnly=True, activationAllowed=False, deploymentAuthorized=False)
            svc = row["service"]
            svc.update(appdirSha256=sha256(host.encode()).hexdigest(), archivalFlag=False, jsonAndBorshOwned=True,
                       externalWalOverride=False, generationSha256=f"{slot+1:064x}")
            old = "old-" + host
            ordinary[unit] = dict(service=dict(svc, peer=old, generationSha256=f"{slot+11:064x}"))
            self.prior[host]["peer"] = sha256(old.encode()).hexdigest()
        restart = dict(ordinary=ordinary, launchers=launchers, release=release)
        self.assertRaises(ValueError, self.verify)
        def verify():
            return h.verify(self.stage, self.live, self.prior, self.samples, restart=restart)
        self.assertEqual(verify()["matchedWatchers"], 4)
        with patch.dict(svc, appdirSha256="ff"*32):
            self.assertRaises(ValueError, verify)
        with patch.dict(self.prior[host], peer=self.samples[host]["peer"]):
            self.assertRaises(ValueError, verify)

    def test_refuse_changed_plan_seat_or_profile(self):
        with patch.dict(self.live["history"], phase="awaiting_child_of_crossing"):
            self.assertRaises(ValueError, self.verify)
        for change in [dict(peer=self.prior["seat5"]["peer"]), dict(slot=True), dict(version=True),
                       dict(models=self.prior["IBM"]["models"][:-1]), dict(policy="b3"*64)]:
            with patch.dict(self.prior["IBM"], change):
                self.assertRaises(ValueError, self.verify)
        svc = self.live["serviceObservations"][h.UNITS["seat7"]]
        for change in [dict(sourceCommit="a"*40), dict(schedule="9"*64), dict(signingAuthorized=True)]:
            with patch.dict(svc, change):
                self.assertRaises(ValueError, self.verify)

    def test_unavailable_stale_or_early_seat_never_counts(self):
        for change in [dict(unavailable="timeout"), dict(epoch=True), dict(slot=False), dict(daa=31999),
                       dict(block="df"*64), dict(authority={}), dict(params=h.gate.IDENTITY["params"])]:
            with patch.dict(self.samples["IBM"], change):
                self.assertRaises(ValueError, self.verify)
        del self.samples["Host95"]
        self.assertRaisesRegex(ValueError, "missing local", self.verify)

    def test_probe_brackets_running_services(self):
        moved = deepcopy(self.live)
        moved["serviceObservations"][h.UNITS["IBM"]]["service"]["generationSha256"] = "ba"*32
        with patch.object(probe, "package", return_value=b"probe"), patch.object(probe, "probe", return_value=self.samples):
            def observe():
                return self.live
            rc = probe.check(self.stage, self.prior, observe=observe, sessions={}, commit="f"*40)
            self.assertFalse(rc["persistent"])
            reader = iter([self.live, moved])
            self.assertRaisesRegex(ValueError, "moved", probe.check, self.stage, self.prior,
                                   observe=lambda: next(reader), sessions={}, commit="f"*40)

    def test_probe_exit_status_and_host_are_bound(self):
        cfg = self.prior["IBM"]
        value = probe.canonical(dict(slot=0, unavailable="ConnectionRefusedError"))
        with patch.object(probe.subprocess, "run", return_value=SimpleNamespace(returncode=1, stdout=value)) as cmd:
            self.assertEqual(probe._read(["ssh", "example"], 0, cfg, b"zip")["slot"], 0)
            shell = cmd.call_args.args[0][-1]
            for part in ["DynamicUser=yes", "InaccessiblePaths=/etc/misaka", "IPAddressAllow=localhost", "--once"]:
                self.assertIn(part, shell)
            cmd.return_value.returncode = 0
            self.assertRaisesRegex(ValueError, "wrong watch outcome", probe._read, ["ssh"], 0, cfg, b"zip")
            self.assertRaisesRegex(ValueError, "wrong watch seat", probe._read, ["ssh"], 1, cfg, b"zip")
