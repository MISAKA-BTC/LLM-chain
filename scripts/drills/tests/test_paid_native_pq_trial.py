"""Offline checks for the native-only four-store trial."""
from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_native_pq_trial as pq
import paid_devnet_checkpoint_four as probe


class TestNativeTrial(unittest.TestCase):
    def setUp(self):
        self.base = dict(network="devnet-1", genesis="1"*128, consensusParamsId="2"*64,
                         consensusScheduleId="3"*64, manifestSha256="4"*64, utxoCommitment="5"*128,
                         premineTxid="6"*128, build=dict(privateIntegrationConfig=True), recoveryDaa=40)
        self.trial = dict(inputSha256="9"*64, genesis="1"*128, priorParamsId="2"*64, priorScheduleId="3"*64,
                          paramsId="7"*64, scheduleId="8"*64, activationDaa=64, recoverySeats=4,
                          recoveryGeneration=1, nativePqVersion=1, evmPq=False, publicDeployment=False)
        self.current = dict(self.base, consensusParamsId="7"*64, consensusScheduleId="8"*64,
                            nativePqTrial=self.trial)

    def test_wrong_cli_combination_stops_before_creating_anything(self):
        for flags in (["--reopen-falcon", "x"], ["--falcon-terms", "x", "y"], ["--extend-native-empty"],
                      ["--account-prefix", "x", "y"], ["--account-undo", "w", "x", "y", "z"]):
            with patch.object(sys, "argv", ["test", "--directory", "none", "--node", "node", "--cli", "cli",
                                            "--commit", "a"*40, "--native-pq-daa", "64", *flags]), \
                    redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
                probe.main()
            self.assertEqual(error.exception.code, 2)

    def test_pre_activation_all_peers(self):
        rows = dict(checkpoint=dict(daa=63, parentDaa=62), nodes=[dict(selectedDaa=63, virtualDaa=63) for _ in range(4)])
        pq.verify_pre_activation(rows, 64)
        for value in (62, 64, 65, 63.0, True):
            rows["nodes"][-1]["selectedDaa"] = value
            with self.subTest(value=value), self.assertRaises(ValueError):
                pq.verify_pre_activation(rows, 64)

    def test_virtual_score_and_exact_headers(self):
        rows = dict(checkpoint=dict(daa=63, parentDaa=62), nodes=[dict(selectedDaa=63, virtualDaa=63) for _ in range(4)])
        for value in (62, 64, 65, 63.0, True, None):
            rows["nodes"][1]["virtualDaa"] = value
            with self.subTest(value=value), self.assertRaises(ValueError):
                pq.verify_pre_activation(rows, 64)
        del rows["nodes"][1]["virtualDaa"]
        with self.assertRaises(ValueError):
            pq.verify_pre_activation(rows, 64)
        rows["nodes"][1]["virtualDaa"] = 63
        for field, value in (("parentDaa", True), ("parentDaa", 64), ("daa", 63.0)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                pq.verify_pre_activation(dict(rows, checkpoint=dict(rows["checkpoint"], **{field: value})), 64)

    def test_profile_and_pin_are_exact(self):
        pq.verify_summary(self.base, self.current, 64, "9"*64)
        for changes in (dict(activationDaa=63), dict(publicDeployment=0), dict(evmPq=True),
                        dict(nativePqVersion=True), dict(recoverySeats=4.0), dict(recoveryGeneration=2),
                        dict(priorParamsId="0"*64), dict(scheduleId="3"*64), dict(inputSha256="0"*64)):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                pq.verify_summary(self.base, dict(self.current, nativePqTrial=dict(self.trial, **changes)), 64, "9"*64)
        for changes in (dict(falconTrial={}), dict(premineTxid="0"*128), dict(consensusParamsId="2"*64)):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                pq.verify_summary(self.base, dict(self.current, **changes), 64, "9"*64)

    @patch.object(pq, "check_genesis_openssl", return_value="openssl")
    @patch.object(pq, "recovery_public")
    def test_order_zero_duplicate_and_boundary(self, public, _):
        keys = [f"{n:0128x}" for n in [4, 1, 3, 2]]
        with self.assertRaises(ValueError):
            pq.trial_input(self.base, 39, range(4))
        public.assert_not_called()
        public.side_effect = keys
        self.assertEqual(pq.trial_input(self.base, 40, range(4))["recovery_roster"], keys)
        for last in ("0"*128, keys[0], "bad"):
            public.side_effect = [*keys[:3], last]
            with self.assertRaises(ValueError):
                pq.trial_input(self.base, 64, range(4))

    def test_never_overwrite_and_reject_wrong_public_format(self):
        with TemporaryDirectory() as temp, patch.object(pq.subprocess, "run") as run, \
                patch.object(pq.subprocess, "check_output", return_value=bytes(len(pq.SPKI)+64)) as output:
            store = Path(temp)
            (store/"keys").mkdir()
            with self.assertRaisesRegex(ValueError, "format"):
                pq.recovery_public("openssl", store)
            self.assertEqual(list((store / "keys").iterdir()), [])
            output.return_value = pq.SPKI + bytes([4])*64
            self.assertEqual(pq.recovery_public("openssl", store), "04"*64)
            self.assertEqual((store/"keys/native-recovery.pem").stat().st_mode & 0o777, 0o600)
            with self.assertRaises(FileExistsError):
                pq.recovery_public("openssl", store)
            self.assertEqual(run.call_count, 3)
