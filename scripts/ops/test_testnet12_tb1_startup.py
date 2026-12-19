from unittest import TestCase
from testnet12_tb1_startup import route


class Startup(TestCase):
    def setUp(self):
        self.timing = dict(preparationWindowAtTip="ready_parent", preparationCandidateBlue=101,
                           execReleaseFromDaa=200, execReleaseWindowAtTip="before")
        self.view = dict(bootstrapPreparation=dict(state="absent", block=None),
                         initialRecovery=dict(state="absent"), timing=self.timing, selectedTipBlueScore=100, nowDaa=199)

    def test_exact_preparation_and_daa_boundary(self):
        self.assertEqual(route(self.view, 101, 199)["stage"], "ReviewBootstrap")
        self.assertEqual(route(self.view, 102, 199)["reason"], "MissingBluePosition")
        self.assertEqual(route(self.view, 101, 200)["reason"], "PreparationDeadline")
        self.assertEqual(route(self.view, 101, 198)["stage"], "Hold")

    def test_renewal_must_not_reuse_initial_authority(self):
        self.timing.update(preparationWindowAtTip="expired", execReleaseWindowAtTip="open")
        self.assertEqual(route(self.view, 101, 199)["stage"], "Wait")
        self.timing["execReleaseWindowAtTip"] = "expired"
        self.assertEqual(route(self.view, 101, 199)["stage"], "ReviewInitialRecovery")
        self.view["initialRecovery"] = dict(state="authorized", authorizationBlock="a")
        self.assertEqual(route(self.view, 101, 199)["stage"], "RestoreOriginal")
        self.view["bootstrapPreparation"] = dict(state="prepared", block="b")
        self.assertEqual(route(self.view, 101, 199)["reason"], "ConflictingPreparation")
        self.view["initialRecovery"] = dict(state="unavailable")
        self.assertEqual(route(self.view, 101, 199)["reason"], "HistoryUnavailable")

    def test_recovery_already_consumed_checks_current_successor(self):
        self.view["initialRecovery"] = dict(state="authorized", profile="commonBondDuties", authorizationBlock="a")
        self.assertEqual(route(self.view, 101, 199)["reason"], "HistoryUnavailable")
        for phase, expected in (("ScheduleRefused", "Hold"), ("CertificateExpired", "Hold"),
                                ("WaitingForService", "RestoreOriginal"), ("RecheckSuccessorStart", "ReviewSuccessor")):
            self.view["currentGeneration"] = dict(assignment="b", stage=phase, signingAuthorized=False)
            self.assertEqual(route(self.view, 101, 199)["stage"], expected)

    def test_reconnect_discards_every_observation_and_does_not_repin(self):
        from contextlib import ExitStack
        from unittest.mock import patch
        from testnet12_tb1_startup import reconnect
        identity = dict(genesis="g", params="p", schedule="s")
        expected = [dict(identity, peer=str(i), importEpoch=3) for i in range(4)]
        closed = []

        class Channel:
            def __init__(self, port, timeout):
                self.port = port

            def close(self):
                closed.append(self)

        with ExitStack() as stack:
            stack.enter_context(patch("testnet12_tb1_startup.rc.pins", return_value=(identity, {})))
            stack.enter_context(patch("misaka_wrpc_json.WsRpc", Channel))
            stack.enter_context(patch("time.sleep"))
            gather = stack.enter_context(patch("testnet12_tb1_startup.collect", side_effect=[ValueError("changed pin"), "rechecked"]))
            self.assertEqual(reconnect([1,2,3,4], expected, b"", b"", b"", attempts=2), "rechecked")
            self.assertEqual(len(set(closed)), 16)
            for call in gather.call_args_list:
                self.assertEqual(call.args[1], expected)
            with self.assertRaisesRegex(ValueError, "ports"):
                reconnect([1,1,3,4], expected, b"", b"", b"")
            expected[0]["params"] = "changed"
            with self.assertRaisesRegex(ValueError, "identities"):
                reconnect([1,2,3,4], expected, b"", b"", b"")
            self.assertEqual(gather.call_count, 2)
