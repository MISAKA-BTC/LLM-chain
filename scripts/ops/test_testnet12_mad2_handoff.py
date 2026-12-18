"""Synthetic review. Never touches a system unit, public DB or real profile."""
from copy import deepcopy
import json
import os
import subprocess
import unittest
from unittest.mock import Mock, patch

import test_testnet12_ordinary_launcher as fixtures
from test_testnet12_public_fence_preflight import snapshot
from testnet12_ordinary_service import PORTS
from testnet12_mad2_handoff import check_local_sample, check_tip, first, gate, launch, review, tip_reader


class Handoff(unittest.TestCase):
    def setUp(self):
        fixture = self.fixture = fixtures.OrdinaryLauncher()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        snap = snapshot(31000, 31004, "1"*128)
        for n in snap["nodes"]:
            n["selectedDaa"] = 31000
        self.tip = dict(before=snap, after=deepcopy(snap), matchingPeers=4, history=gate.history_counts({}),
                        nativePostStateRoot="3"*128, diagnosticOnly=True, atomicSnapshot=False,
                        activationAllowed=False, crossingVerified=False, signingAuthorized=False)
        candidate = dict(blue=31103, daa=31004, parents=["1"*128], palwStateRoot="3"*128)
        self.view = dict(candidate=candidate, nativePostStateRoot=self.tip["nativePostStateRoot"], history=gate.history_counts({}),
                         courtRows=91, kernel=dict(totalRows=125, rowsSha256="d"*64, ledgerRoot="b"*128, auxRoot="c"*128))
        self.tip.update(deepcopy(self.view), peerViews=[dict(peer=str(i), importEpoch=0, **deepcopy(self.view))
                                                      for i in range(4)])
        self.local = dict(service=dict(peer="0", importEpoch=0, generationSha256="4"*64))
        for obj, name, value in [(launch, "inspect_running", self.local), (tip_reader, "sample", self.view),
                                 (tip_reader, "WsRpc", Mock())]:
            mock = patch.object(obj, name, return_value=value)
            mock.start()
            self.addCleanup(mock.stop)
        self.stage = dict(version=1, genesis=gate.IDENTITY["genesis"], network=first.network_domain(gate.IDENTITY["genesis"]),
                          prior_identity_id=first.PRIOR_IDENTITY, prior_params_id=gate.IDENTITY["params"],
                          prior_schedule_id=gate.IDENTITY["schedule"], activation_daa=31004, admission_plan="4"*128,
                          adoption_anchor=dict(block="1"*128, daa_score=31000, blue_score=31100, palw_state="3"*128))
        governance = dict(service_until_exclusive=28714, admission_plan=self.stage["admission_plan"])
        old = dict(palw_common_duty=dict(model_governance=governance))
        original = json.dumps(old).encode()
        self.prior = launch.OLD / "profile.json"
        self.prior.write_bytes(original)
        gate_patch = patch.object(gate, "PROFILE_SHA256", fixtures.digest(original))
        gate_patch.start()
        self.addCleanup(gate_patch.stop)
        launch.previous.PROFILE = gate.PROFILE_SHA256
        raw = json.dumps(dict(old, palw_mad2_first=self.stage)).encode()
        self.digest = fixtures.digest(raw)
        self.path = launch.NEW / f"mad2-{self.digest}.json"
        self.path.write_bytes(raw)
        self.native = dict(gate.IDENTITY, params="5"*64, schedule="6"*64,
                           network="testnet-12", identity=first.PRIOR_IDENTITY)
        output = json.dumps(self.native) + "\n"
        self.receipt = fixtures.digest(output.encode())
        seeder = launch.NEW / "misaka-dnsseeder"
        seeder.write_text(f"""#!/bin/bash
# {launch.CANDIDATE}
[[ "$*" == '--network-id testnet-12 --check-profile --override-params-file {self.path}' ]] || exit 2
echo '{output.strip()}'
""")
        seeder.chmod(0o700)
        self.seeder = fixtures.digest(seeder.read_bytes())

    def install_fixture(self, unit):
        guard = f'[[ $(sha256sum "{self.prior}" | cut -d" " -f1) == {gate.PROFILE_SHA256} ]] || exit 78\n'
        port = PORTS[unit]
        listeners = [f"--rpclisten-json=127.0.0.1:{port}", f"--rpclisten-borsh=127.0.0.1:{port-1}"]
        script = self.fixture.fixture(unit, listeners).replace("ARGS=(", guard + "ARGS=(")
        launch.TEMPLATES[unit] = fixtures.digest(script.encode())
        (launch.OLD / "start-candidate").write_text(script)
        launch.stage(unit, self.fixture.sha)

    def inspect(self, unit, **changes):
        params = dict(node_sha=self.fixture.sha, seeder_sha=self.seeder, digest=self.digest,
                      native_sha=self.receipt, tip=self.tip)
        return review(unit, **(params | changes))

    def test_handoff_requires_current_crossing_not_just_future_activation(self):
        for candidate, valid in ((31000, False), (31003, False), (31004, True),
                                 (31005, True), (31004 + first.SERVICE_DURATION - 1, True),
                                 (31004 + first.SERVICE_DURATION, False)):
            report = deepcopy(self.tip)
            for edge in ("before", "after"):
                for n in report[edge]["nodes"]:
                    n["virtualDaa"] = candidate
            report["candidate"]["daa"] = candidate
            with self.subTest(daa=candidate):
                if valid:
                    check_tip(report, self.stage)
                else:
                    with self.assertRaisesRegex(ValueError, "does_not_cross"):
                        check_tip(report, self.stage)

    def test_handoff_rejects_stale_template_and_legacy_receipt(self):
        for change in (None, self.view["candidate"] | dict(daa=31005),
                       self.view["candidate"] | dict(palwStateRoot="2"*128)):
            with self.assertRaises(ValueError):
                check_tip(self.tip | dict(candidate=change), self.stage)
        self.view["candidate"]["blue"] += 1
        with self.assertRaisesRegex(ValueError, "local_tip_view_changed"):
            check_local_sample(next(iter(launch.TEMPLATES)), self.fixture.sha, self.tip)

    def test_reject_previous_parent_at_same_selected_daa(self):
        # T12 observed a direct child at unchanged DAA and blue score +2.
        report = deepcopy(self.tip)
        for side in ("before", "after"):
            cp = report[side]["checkpoint"]
            cp.update(parent=cp["block"], block="2"*128, blue=cp["blue"]+2)
            for node in report[side]["nodes"]:
                node["sink"] = cp["block"]
        report["candidate"]["parents"] = [cp["block"]]
        with self.assertRaisesRegex(ValueError, "wrong_selected_post_state_or_parent"):
            check_tip(report, self.stage)
        stage = deepcopy(self.stage)
        stage["adoption_anchor"].update(block=cp["block"], blue_score=cp["blue"])
        check_tip(report, stage)

    def test_preview_four_units_without_installing(self):
        for unit in launch.TEMPLATES:
            with self.subTest(unit=unit):
                self.install_fixture(unit)
                path = launch.NEW / "start-candidate"
                original = path.read_bytes()
                with patch.object(launch, "capture", wraps=launch.capture) as capture:
                    result = self.inspect(unit)
                script = capture.call_args.args[0]
                self.assertEqual(path.read_bytes(), original)
                self.assertEqual(result["launcherPreviewSha256"], fixtures.digest(script.encode()))
                self.assertFalse(result["deploymentAuthorized"] or result["activationAllowed"])
                self.assertEqual(script.count(str(self.path)), 2)
                self.assertNotIn(str(self.prior), script)
                cp = launch.previous.CHECKPOINT + self.native["params"]
                self.assertEqual(cp in script, unit == launch.IBM)
                self.assertNotIn(launch.previous.NEW_CHECKPOINT, script)
                self.assertEqual(("export " + launch.ENV_CHECKPOINT + "=" + cp.split("=")[1]) in script,
                                 unit == launch.RELAY)
                if unit == launch.RELAY:
                    body = script.replace(launch.previous.FINAL_EXEC, 'echo "$KASPAD_TRUSTED_CHECKPOINT"')
                    for inherited in [launch.STALE_CHECKPOINT, launch.CURRENT_CHECKPOINT, "unexpected"]:
                        proc = subprocess.run(["bash", "-s"], input=body, capture_output=True, text=True,
                                              env=dict(os.environ, KASPAD_TRUSTED_CHECKPOINT=inherited))
                        if inherited == "unexpected":
                            self.assertEqual(proc.returncode, 78)
                        else:
                            self.assertEqual(proc.stdout.strip(), cp.split("=")[1])
                path.unlink()

    def test_reject_detached_or_legacy_sample(self):
        for changes in [dict(nativePostStateRoot=None), dict(nativePostStateRoot="c"*128),
                        dict(history={}), dict(history=self.tip["history"] | {"authority": False}),
                        dict(history=self.tip["history"] | {"boundary": 1}), dict(matchingPeers=3),
                        dict(activationAllowed=True), dict(atomicSnapshot=True)]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                check_tip(self.tip | changes, self.stage)
        self.tip["after"]["nodes"][0]["importEpoch"] += 1
        with self.assertRaises(ValueError):
            check_tip(self.tip, self.stage)

    def test_refuse_mixed_or_detached_peer_views(self):
        def read():
            return check_local_sample(launch.IBM, self.fixture.sha, self.tip)
        self.assertEqual(read()["generationSha256"], "4"*64)
        for change in (dict(nativePostStateRoot="8"*128), dict(courtRows=92),
                       dict(history=self.view["history"] | {"seat": False}), dict(kernel={})):
            with patch.object(tip_reader, "sample", return_value=self.view | change), self.assertRaises(ValueError):
                read()
        self.tip["peerViews"][3]["history"]["authority"] = 1
        with self.assertRaisesRegex(ValueError, "individual_tip"):
            read()

    def test_refuse_service_change_and_unknown_peer(self):
        for change in (dict(peer="stranger"), dict(importEpoch=1), dict(generationSha256="7"*64)):
            other = dict(service=self.local["service"] | change)
            pairs = [[self.local, other]]
            if "generationSha256" not in change:
                pairs.append([other, other])
            for pair in pairs:
                with patch.object(launch, "inspect_running", side_effect=pair), self.assertRaises(ValueError):
                    check_local_sample(launch.IBM, self.fixture.sha, self.tip)

    def test_reject_changed_pins_and_launcher(self):
        self.install_fixture(launch.IBM)
        for field in ("node_sha", "seeder_sha", "digest", "native_sha"):
            with self.subTest(field=field), self.assertRaises((ValueError, FileNotFoundError)):
                self.inspect(launch.IBM, **{field: "7"*64})
        (launch.NEW / "start-candidate").write_bytes(b"exit 0")
        with self.assertRaises(ValueError):
            self.inspect(launch.IBM)

    def fleet(self):
        from testnet12_mad2_fleet import compare
        import test_testnet12_ordinary_service as services
        fixture = services.TestServices()
        fixture.setUp()
        before = fixture.rows
        previews = []
        tip = json.dumps(self.tip).encode()
        for unit, row in before.items():
            row["binarySha256"] = self.fixture.sha
            self.local["service"] = row["service"]
            self.local["service"]["generationSha256"] = fixtures.digest(unit.encode())
            self.install_fixture(unit)
            previews.append(dict(self.inspect(unit), tipSha256=fixtures.digest(tip)))
            (launch.NEW / "start-candidate").unlink()
        native = (json.dumps(self.native) + "\n").encode()
        inputs = dict(original=self.prior.read_bytes(), profile=self.path.read_bytes(), native=native, tip=tip,
                      pins=dict(node=self.fixture.sha, seeder=self.seeder, profile=self.digest, native=self.receipt,
                                tip=fixtures.digest(tip)))
        after = deepcopy(before)
        return lambda: compare(before, previews, after, **inputs), previews, after, inputs

    def test_compare_four_local_previews(self):
        check, previews, after, inputs = self.fleet()
        previews.reverse()
        result = check()
        self.assertEqual((result["matchedUnits"], result["activationDaa"]), (4, 31004))
        for key in ("deploymentAuthorized", "activationAllowed", "signingAuthorized", "crossingVerified"):
            self.assertIs(result[key], False)
        after[launch.IBM]["service"]["generationSha256"] = "8"*64
        with self.assertRaisesRegex(ValueError, "service set changed"):
            check()

    def test_mixed_previews(self):
        check, previews, after, inputs = self.fleet()
        original = previews[0]
        for change in (dict(unit=previews[1]["unit"]), dict(localSample=previews[1]["localSample"]),
                       dict(launcherPreviewSha256=previews[1]["launcherPreviewSha256"]),
                       dict(localSample=original["localSample"] | dict(importEpoch=False)),
                       dict(activationDaa=31005), dict(activationAllowed=0), dict(binarySha256="4"*64),
                       dict(nativeSha256="5"*64), dict(launcherPreviewSha256="0"*64), dict(tipSha256="6"*64)):
            previews[0] = original | change
            with self.subTest(fields=list(change)), self.assertRaises(ValueError):
                check()
        previews.pop()
        with self.assertRaises(ValueError):
            check()

    def test_detached_receipts(self):
        check, previews, after, inputs = self.fleet()
        for name in ("original", "tip", "profile", "native"):
            inputs[name] += b" "
            with self.subTest(name=name), self.assertRaises(ValueError):
                check()
            inputs[name] = inputs[name][:-1]
        self.tip["peerViews"][1]["courtRows"] += 1
        inputs["tip"] = json.dumps(self.tip).encode()
        inputs["pins"]["tip"] = fixtures.digest(inputs["tip"])
        for row in previews:
            row["tipSha256"] = inputs["pins"]["tip"]
        with self.assertRaisesRegex(ValueError, "individual_tip_views"):
            check()

    def test_fleet_cli(self):
        import sys
        from pathlib import Path
        from tempfile import TemporaryDirectory
        import testnet12_mad2_fleet as fleet
        check, previews, rows, inputs = self.fleet()
        with TemporaryDirectory() as tmp:
            cmd = [fleet.__file__]
            for name, value in inputs["pins"].items():
                cmd.extend([f"--{name}-sha256", value])
            for name in ("original", "profile", "native", "tip", "before", "after"):
                path = Path(tmp) / name
                path.write_bytes(inputs.get(name, json.dumps(rows).encode()))
                cmd.extend([f"--{name}", str(path)])
            cmd.append("--previews")
            for i, row in enumerate(previews):
                path = Path(tmp) / str(i)
                path.write_text(json.dumps(row))
                cmd.append(str(path))
            # The synthetic original pin exists in this test process only.
            with patch.object(sys, "argv", cmd), patch("builtins.print") as out:
                self.assertEqual(fleet.main(), 0)
                self.assertEqual(json.loads(out.call_args.args[0]), check())
                path.write_text('{"unit":"a","unit":"b"}')
                self.assertEqual(fleet.main(), 1)

    def test_successor_process_and_fleet(self):
        import testnet12_mad2_running as running
        _, previews, ordinary, inputs = self.fleet()
        live = {}
        for preview in previews:
            unit = preview["unit"]
            self.install_fixture(unit)
            pins = {k: v for k, v in inputs["pins"].items() if k != "tip"}
            script, identity, _ = running.reviewed_script(unit, **dict(
                node_sha=pins["node"], seeder_sha=pins["seeder"], digest=pins["profile"], native_sha=pins["native"]))
            path = launch.NEW / "start-mad2"
            path.write_text(script)
            args = launch.capture(script)
            svc = deepcopy(ordinary[unit]["service"])
            svc["generationSha256"] = fixtures.digest(("new/" + unit).encode())
            with patch.object(launch, "_live_arguments", return_value=(123, args)) as proc, \
                    patch.object(running, "profile_observation", return_value=svc) as rpc:
                def inspect():
                    return running.inspect(unit, **pins, launcher=preview["launcherPreviewSha256"])
                live[unit] = inspect()
                checkpoint = (launch.previous.CHECKPOINT + self.native["params"]).split("=")[1]
                proc.assert_called_with(unit, launch.NEW, path, checkpoint)
                rpc.assert_called_with(unit, 123, args, identity)
                if unit == launch.RELAY:
                    launch._check_environment(unit, checkpoint, f"KASPAD_TRUSTED_CHECKPOINT={checkpoint}".encode())
                    with self.assertRaises(ValueError):
                        launch._check_environment(unit, checkpoint, f"KASPAD_TRUSTED_CHECKPOINT={launch.CURRENT_CHECKPOINT}".encode())
                    proc.return_value = (123, args + [b"--yes"])
                    with self.assertRaisesRegex(ValueError, "arguments changed"):
                        inspect()
                    proc.side_effect = [(123, args), (124, args)]
                    with self.assertRaisesRegex(ValueError, "service changed"):
                        inspect()
                    path.write_text(script + "# drift")
                    with self.assertRaisesRegex(ValueError, "file digest"):
                        inspect()
            path.unlink()
            (launch.NEW / "start-candidate").unlink()

        snap = deepcopy(self.tip["before"])
        for row in [snap["checkpoint"], *snap["nodes"]]:
            row.update(identity)
        report = dict(before=snap, after=deepcopy(snap), miningAuthorized=0, signingAuthorized=False,
                      diagnosticOnly=True, activationAllowed=False)

        def collect(first, last):
            with patch.object(running.follow, "collect", return_value=report) as reader:
                result = running.collect([], [], Mock(side_effect=[first, last]), previews,
                                         ordinary_before=ordinary, ordinary_after=deepcopy(ordinary), **inputs)
                reviewed = json.loads(inputs["profile"])["palw_mad2_first"]
                expected = running.sha3_512(running.follow.DOMAIN + running.follow.encoded(reviewed)).hexdigest()
                self.assertEqual(reader.call_args.kwargs["owner_stage_id"], expected)
                return result

        result = collect(live, deepcopy(live))
        self.assertEqual(result["matchedServices"], 4)
        self.assertEqual(result["miningAuthorized"], 0)
        self.assertFalse(result["deploymentAuthorized"] or result["activationAllowed"])
        for key, value in (("appdirSha256", "f"*64), ("archivalFlag", True), ("importEpoch", 1),
                           ("generationSha256", ordinary[launch.IBM]["service"]["generationSha256"]),
                           ("peer", "unrelated")):
            bad = deepcopy(live)
            bad[launch.IBM]["service"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                collect(bad, bad)
        with self.assertRaisesRegex(ValueError, "changed during"):
            collect(live, bad)
        report["after"]["nodes"][0]["importEpoch"] = 2
        with self.assertRaisesRegex(ValueError, "different successor RPC"):
            collect(live, live)
