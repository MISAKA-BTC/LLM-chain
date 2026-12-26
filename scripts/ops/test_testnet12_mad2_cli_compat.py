"""Exercise the ordinary pre-cutover reader with a synthetic view and no real RPC."""
from copy import deepcopy
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_cli_compat as compat
from testnet12_mad2_follow import SERVICE_SEATS


class PreCutover(TestCase):
    def setUp(self):
        self.tip = "1"*128
        self.parent = "2"*128
        self.cp = dict(block=self.tip, parent=self.parent, daa=31955, parentDaa=31954)
        self.manifest = SERVICE_SEATS.read_bytes()
        auth, _, _ = compat.roster(self.manifest)
        c = compat.carriers
        migration = dict(migrationPending=False, migrationCompleted=False, moe3Exists=False,
                         marketEligibleUnderMigrationRules=True, enrollmentMarketError=None)
        binding = dict(inventory=c.INVENTORY, container=c.CONTAINER, registeredHex64MarketEligible=True,
                       activeRegistrant=dict(outpoint=c.REGISTRANT_BOND, address=c.ADDRESS))
        binding["class"] = c.CLASS
        self.view = dict(**auth, plan=compat.document(self.manifest)["planId"], bindingReview=binding,
                         daa=31954, reviewDaa=31955, serviceUntilExclusive=28714, authorityEnrolled=False,
                         selectedParent=self.parent, migrationActivationDaa=24618, commonRolesActivationDaa=24618,
                         initialRecoveryActivationDaa=24618, genesisMarkets=[migration],
                         committeeConsentTransactionPresent=False, marketAndAuthorityPreflightPassed=False,
                         coinbaseSpendMaturityDaa=600)
        self.refusal = SimpleNamespace(returncode=1, stdout=b"", stderr=compat.canonical(compat.DENIAL))

    def test_expired_ordinary_review(self):
        def validate():
            return compat.validate(self.view, self.refusal, self.cp, self.manifest)
        self.assertEqual(len(validate()), 64)
        for changes in (dict(daa=31953), dict(reviewDaa=31954), dict(authorityEnrolled=True),
                        dict(serviceUntilExclusive=32000), dict(version=True), dict(coinbaseSpendMaturityDaa=False),
                        dict(rosterMarker="f"*128), dict(marketAndAuthorityPreflightPassed=True),
                        dict(bindingReview=self.view["bindingReview"] | dict(container=None))):
            with self.subTest(keys=list(changes)), patch.dict(self.view, changes):
                self.assertRaises(ValueError, validate)
        for changes in (dict(returncode=0), dict(stdout=b"unexpected"),
                        dict(stderr=compat.canonical(dict(compat.DENIAL, exitCode=True))),
                        dict(stderr=compat.canonical(dict(compat.DENIAL, error="rpc timeout")))):
            with patch.dict(vars(self.refusal), changes):
                self.assertRaises(ValueError, validate)

    def setup_host(self):
        self.unit = compat.launch.IBM
        self.release = {"kaspad":"1"*64, "misaka":"2"*64, "misaka-dnsseeder":"3"*64}
        self.check_release = self.enterContext(patch.object(compat.bundle, "check_release"))
        self.enterContext(patch.object(compat.launch, "check_file"))
        self.enterContext(patch.object(compat, "MANIFEST", SERVICE_SEATS))
        self.enterContext(patch.object(compat.launch, "inspect_running", return_value={"service":"ordinary"}))
        self.obs = self.enterContext(patch.object(compat.bundle.service_unit, "observe", return_value=dict(pid=12)))
        self.enterContext(patch.object(compat.carriers, "WsRpc", return_value=Mock()))
        self.dag = dict(sink=self.tip, virtualDaaScore=31956, network="testnet-12")
        self.info = self.enterContext(patch.object(compat.carriers, "synced_dag_info", return_value=self.dag))
        self.enterContext(patch.object(compat, "selected", side_effect=lambda _, key:
                                      deepcopy(self.cp) if key == self.tip else dict(daa=31954)))
        self.enterContext(patch.object(compat, "check_inputs", return_value={"coins":2}))
        self.enterContext(patch.object(compat.carriers, "check_live_profile"))
        self.commands = self.enterContext(patch.object(compat.subprocess, "run"))
        self.ok = SimpleNamespace(returncode=0, stdout=compat.canonical(self.view), stderr=b"")
        self.commands.side_effect = [self.ok, self.refusal]*2

    def compare(self):
        return compat.compare(self.unit, "4"*64, release=self.release)

    def test_both_pins_and_only_read_commands(self):
        self.setup_host()
        result = self.compare()
        self.assertTrue(result["successorCompared"])
        self.assertFalse(result["signingAuthorized"] or result["activationAllowed"])
        self.assertEqual(self.check_release.call_count, 2)
        cmds = [call.args[0] for call in self.commands.call_args_list]
        self.assertEqual([cmd[0] for cmd in cmds], [str(compat.launch.NEW/"misaka")]*2+[str(compat.bundle.ROOT/"misaka")]*2)
        self.assertEqual([cmd[cmd.index("mining")+1] for cmd in cmds],
                         ["review-mad2-enrollment", "review-mad2-service-bonds"]*2)
        self.assertTrue(all(cmd[cmd.index("--pinned-block")+1] == self.tip for cmd in cmds))

    def test_unverified_successor_never_falls_back(self):
        self.setup_host()
        self.check_release.side_effect = ValueError("different build")
        self.assertRaisesRegex(ValueError, "different build", self.compare)
        self.commands.assert_not_called()

    def test_reject_otherwise_valid_different_review(self):
        self.setup_host()
        changed = SimpleNamespace(returncode=0, stdout=compat.canonical(self.view | dict(extra=1)), stderr=b"")
        self.commands.side_effect = [self.ok, self.refusal, changed, self.refusal]
        self.assertRaisesRegex(ValueError, "successor review differs", self.compare)

    def test_reject_changed_clock_or_service(self):
        self.setup_host()
        self.info.side_effect = [self.dag, self.dag | dict(virtualDaaScore=31957)]
        self.assertRaisesRegex(ValueError, "checkpoint changed", self.compare)
        self.info.side_effect = None
        self.commands.side_effect = [self.ok, self.refusal]*2
        self.obs.side_effect = [dict(pid=12), dict(pid=13)]
        self.assertRaisesRegex(ValueError, "service changed", self.compare)

    def test_baseline_does_not_claim_successor(self):
        self.setup_host()
        result = compat.compare(self.unit, "4"*64, release=None)
        self.assertFalse(result["successorCompared"])
        self.assertIsNone(result["successorCommit"])
        self.check_release.assert_not_called()
        self.assertEqual(self.commands.call_count, 2)

    def test_rewards_bracket_both_cli_versions(self):
        self.setup_host()
        sample = dict(balancesSha256=compat.balances.BALANCES, parentsSha256="6"*64)
        events = []

        def read(*args):
            events.append(self.commands.call_count)
            return sample

        with patch.object(compat.launch, "inspect_running", return_value=dict(service=dict(peer="p", importEpoch=2))), \
             patch.object(compat.balances, "read", side_effect=read):
            view = compat.compare(self.unit, "4"*64, release=self.release, tracked={"test":1})
        self.assertEqual(events, [0, 4])
        self.assertEqual(view["reader"]["importEpoch"], 2)
        self.assertEqual(view["tracked"], sample)

    def test_moved_parents_even_if_cli_views_match(self):
        self.setup_host()
        with patch.object(compat.launch, "inspect_running", return_value=dict(service=dict(peer="p", importEpoch=2))), \
             patch.object(compat.balances, "read", side_effect=[dict(parentsSha256="6"*64), dict(parentsSha256="7"*64)]):
            self.assertRaisesRegex(compat.balances.Rejected, "virtual_parents_moved", compat.compare,
                                   self.unit, "4"*64, release=self.release, tracked={"test":1})
