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
