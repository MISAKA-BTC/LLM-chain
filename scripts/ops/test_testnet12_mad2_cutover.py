"""Synthetic four-host capture and crash recovery. No service state or real keys."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_prepare as fixture
import test_testnet12_ordinary_service as services
import testnet12_mad2_cutover as archive
from testnet12_mad2_cutover import canonical, fleet
from testnet12_mad2_first_preflight import PRIOR_IDENTITY


def sha(data):
    return sha256(data).hexdigest()


class Cutover(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.archive = archive.Archive(self.root)
        self.operations = "7"*40
        self.release = {k: sha(k.encode()) for k in ("kaspad", "misaka", "misaka-dnsseeder")}
        self.options = dict(operations=self.operations, release=self.release)
        f = fixture.Standalone()
        f.setUp()
        self.original = canonical(f.old)
        self.enterContext(patch.object(fixture.prep.gate, "PROFILE_SHA256", sha(self.original)))
        tip = canonical(f.tip)
        profile, review = fleet.prepare(self.original, tip, sha(tip), 31001)
        snapshot = dict(tip=tip, profile=profile, review=review)
        self.enterContext(patch.object(fleet.window, "capture", return_value=snapshot))
        self.final = dict(block="a"*128, daa=31000, virtual=31002, parents=["a"*128])
        self.enterContext(patch.object(fleet.window, "scan", return_value=[self.final]*4))
        inputs = services.TestServices()
        inputs.setUp()
        identity = dict(fixture.prep.gate.IDENTITY, params="1"*64, schedule="2"*64)
        native = canonical(dict(identity, identity=PRIOR_IDENTITY, network="testnet-12")) + b"\n"
        pins = dict(node="e"*64, seeder="9"*64, profile=sha(profile), native=sha(native), tip=sha(tip))
        self.channels = {}
        for unit, service in inputs.rows.items():
            svc = service["service"]
            svc["generationSha256"] = sha(unit.encode())
            service.update(profileSha256=sha(self.original), launcherSha256=archive.bundle.service_unit.PINS[unit][1],
                           activationAllowed=False, deploymentAuthorized=False)
            peer = sha(svc["peer"].encode())
            local = dict(peerSha256=peer, importEpoch=svc["importEpoch"])
            preview = dict(unit=unit, sourceCommit=service["sourceCommit"], binarySha256=pins["node"],
                           seederSha256=pins["seeder"], profileSha256=pins["profile"], nativeSha256=pins["native"],
                           tipSha256=pins["tip"], activationDaa=31001, **identity, diagnosticOnly=True,
                           deploymentAuthorized=False, activationAllowed=False, crossingVerified=False,
                           launcherPreviewSha256=sha(("preview"+unit).encode()),
                           localSample=dict(local, generationSha256=svc["generationSha256"]))
            staged = fleet.staging._record(preview, self.release, sha(("launcher"+unit).encode()))
            row = dict(unit=unit, pins=pins, native=native.hex(), before=service, after=service,
                       staged=staged, activationDaa=31001, stageId=review["stageId"], diagnosticOnly=True,
                       activationAllowed=False, signingAuthorized=False, deploymentAuthorized=False)
            tracked = dict(balancesSha256=fleet.window.balances.BALANCES,
                           parentsSha256=archive.digest(self.final["parents"]))
            view = dict(unit=unit, tracked=tracked, successorCompared=True, successorRelease=self.release,
                        successorCommit=archive.bundle.SOURCE, feeInputsSha256=fleet.window.FEE_INPUTS,
                        signingAuthorized=False, activationAllowed=False)
            comparison = dict(unit=unit, result=view, signingAllowed=False, reader=local)
            channel = Mock(peer=peer, epoch=0, commit=self.operations, tracked=True, comparison=comparison)
            channel.evaluate.return_value = row
            channel.read.return_value = dict(local, block=self.final["block"], tracked=tracked,
                                             feeInputsSha256=fleet.window.FEE_INPUTS, signingAuthorized=False,
                                             activationAllowed=False, viewSha256=archive.digest(fleet.window.check_views(f.tip)))
            self.channels[unit] = channel
        self.first, self.second = list(self.channels)[:2]

    def run_capture(self):
        return fleet.collect(self.channels, self.channels, self.original, "e"*64, "9"*64, self.release,
                             31001, archive=self.archive)

    def recover(self):
        return archive.restore(self.archive.path, self.archive.receipt, **self.options)

    def test_replay_pinned_observations_without_another_request(self):
        result = self.run_capture()
        self.assertEqual(result, self.recover())
        self.assertTrue(result["native"].endswith(b"\n"))
        for channel in self.channels.values():
            channel.evaluate.assert_called_once()
            channel.read.assert_called_once()
        self.assertRaisesRegex(ValueError, "reused archive", self.run_capture)
        with patch.dict(self.options, operations="5"*40):
            self.assertRaisesRegex(ValueError, "different cutover source", self.recover)
        with patch.dict(self.options, release=dict(self.release, misaka="6"*64)):
            self.assertRaisesRegex(ValueError, "different cutover source", self.recover)

    def test_interrupted_native_reads_preserve_only_returned_hosts(self):
        self.channels[self.first].evaluate.side_effect = TimeoutError
        self.assertRaises(TimeoutError, self.run_capture)
        self.assertTrue((self.archive.path / "rejections.json").is_file())
        self.assertTrue((self.archive.path / "intent.json").is_file())
        for unit in self.channels:
            self.assertEqual((self.archive.path / (unit+".json")).is_file(), unit != self.first)
        self.assertFalse((self.archive.path / "receipt.json").exists())
        self.assertRaises(FileNotFoundError, self.recover)

    def test_expired_closing_has_no_receipt(self):
        self.final["virtual"] += 1
        self.assertRaisesRegex(ValueError, "expired after", self.run_capture)
        self.assertEqual(len(list(self.archive.path.glob("*.service.json"))), 4)
        self.assertFalse((self.archive.path / "receipt.json").exists())

    def test_peer_permutation_rejected_despite_same_four_peer_set(self):
        a, b = self.channels[self.first], self.channels[self.second]
        a.peer, b.peer = b.peer, a.peer
        a.comparison["reader"], b.comparison["reader"] = b.comparison["reader"], a.comparison["reader"]
        self.assertRaisesRegex(ValueError, "per-unit CLI", self.run_capture)
        self.assertFalse((self.archive.path / "receipt.json").exists())

    def test_mixed_commit_refused_before_remote_staging(self):
        self.channels[self.first].commit = "f"*40
        self.assertRaisesRegex(ValueError, "mixed operations", self.run_capture)
        for channel in self.channels.values():
            channel.evaluate.assert_not_called()

    def test_truncation_replacement_and_indirect_records(self):
        self.run_capture()
        root = self.archive.path
        for name in ("intent.json", self.first+".json", "receipt.json"):
            with self.subTest(name=name):
                path = root/name
                data = path.read_bytes()
                path.write_bytes(data[:-1])
                self.assertRaisesRegex(ValueError, "different cutover record", self.recover)
                path.write_bytes(data)
                path.chmod(0o644)
                self.assertRaisesRegex(ValueError, "unsafe cutover record", self.recover)
                path.chmod(0o600)
                other = root/"alias"
                other.hardlink_to(path)
                self.assertRaisesRegex(ValueError, "unsafe cutover record", self.recover)
                other.unlink()
        (root/(self.first+".json")).write_bytes((root/(self.second+".json")).read_bytes())
        self.assertRaisesRegex(ValueError, "different cutover record", self.recover)

    def test_altered_launcher_cannot_complete_even_if_read_twice(self):
        row = self.channels[self.first].evaluate.return_value
        row["before"]["launcherSha256"] = "d"*64
        self.assertRaisesRegex(ValueError, "different ordinary launcher", self.run_capture)
        self.assertFalse((self.archive.path / "receipt.json").exists())

    def test_forged_success_flag_cannot_be_replayed_with_a_new_digest(self):
        self.run_capture()
        path = self.archive.path / "receipt.json"
        receipt = archive.document(path.read_bytes())
        receipt["activationAllowed"] = True
        path.write_bytes(canonical(receipt))
        self.assertRaisesRegex(ValueError, "wrong cutover receipt", archive.restore,
                               self.archive.path, archive.digest(receipt), **self.options)

    def test_mutated_host_record_before_last_response_refused(self):
        first = self.channels[self.first].read
        def corrupt(*args):
            (self.archive.path / (self.second+".json")).write_bytes(b"{}")
            return first.return_value
        first.side_effect = corrupt
        self.assertRaisesRegex(ValueError, "different cutover record", self.run_capture)
        self.assertFalse((self.archive.path / "receipt.json").exists())
