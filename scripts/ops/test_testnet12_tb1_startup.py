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
            self.generation(phase, start=200 if phase == "WaitingForService" else 199)
            self.assertEqual(route(self.view, 101, 199)["stage"], expected)

    def generation(self, phase, start=199):
        current = dict(assignment="b"*128, generation=2, stage=phase, signingAuthorized=False, roleDeadlineExclusiveDaa=199,
                       successor=dict(assignment="c"*128, authority="d"*128, resultBlock="e"*128,
                                      certificateBlock="f"*128, commitment="a"*128, keysRegistered=4,
                                      serviceFromDaa=start, serviceUntilExclusive=210))
        self.view.update(initialRecovery=dict(state="authorized", profile="commonBondDuties", authorizationBlock="a",
                                              assignment="1"*128, generation=1),
                         currentGeneration=current)
        return current

    def test_predecessor_expiry_precedes_role_expiry(self):
        for phase in ("AwaitingSuccessorKeys", "AwaitingCertificate"):
            row = self.generation(phase)
            row.update(roleProtection={}, roleDeadlineExclusiveDaa=220)
            self.assertEqual(route(self.view, 101, 199)["reason"], "MissingCertificateDeadline")
            for cut in (None, 0, True, 221):
                row["successor"]["certificateDeadlineExclusiveDaa"] = cut
                self.assertEqual(route(self.view, 101, 199)["reason"], "InvalidCertificateDeadline")
            row["successor"]["certificateDeadlineExclusiveDaa"] = 200
            self.assertEqual(route(self.view, 101, 199)["stage"], "RestoreOriginal")
            self.assertEqual(route(self.view, 101, 200)["reason"], "CertificateExpired")

    def test_reconnected_candidate_must_fit_original_window(self):
        for stage, reason in (("AwaitingRolePublication", "RoleExpired"), ("AwaitingCertificate", "CertificateExpired")):
            self.generation(stage)["roleDeadlineExclusiveDaa"] = 200
            self.assertEqual(route(self.view, 101, 199)["stage"], "RestoreOriginal")
            self.assertEqual(route(self.view, 101, 200)["reason"], reason)
        self.generation("RecheckSuccessorStart", start=200)
        self.assertEqual(route(self.view, 101, 200)["reason"], "PrematureSuccessorStart")
        self.generation("RecheckSuccessorStart")
        self.assertEqual(route(self.view, 101, 209)["stage"], "ReviewSuccessor")
        self.assertEqual(route(self.view, 101, 210)["reason"], "SuccessorExpired")

    def test_unrecognized_profile_or_lineage_cannot_fall_back_to_legacy(self):
        self.generation("RecheckSuccessorStart")
        self.view["initialRecovery"]["profile"] = "unknown"
        self.assertEqual(route(self.view, 101, 199)["stage"], "Hold")
        for generation in (0, 1, True):
            self.generation("RecheckSuccessorStart")["generation"] = generation
            self.assertEqual(route(self.view, 101, 199)["stage"], "Hold")

    def test_no_substitute_when_reorg_loses_successor_evidence(self):
        for change in (dict(keysRegistered=3), dict(certificateBlock=None), dict(assignment="b"*128),
                       dict(refusal="capacity"), dict(serviceFromDaa=True), dict(serviceUntilExclusive=199)):
            self.generation("RecheckSuccessorStart")["successor"].update(change)
            result = route(self.view, 101, 199)
            self.assertEqual(result["stage"], "Hold")
            self.assertFalse(result["signingAuthorized"] or result["submitted"])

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
