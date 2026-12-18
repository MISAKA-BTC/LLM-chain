from collections import Counter
from unittest import TestCase

from testnet12_tb1_cut_bodies import activation_window
from testnet12_tb1_full_room import activation_lead, assess, role_room


def rows(count):
    return [(str(i), 100+i, 10+i, 120000*i) for i in range(count)]


class RoomTests(TestCase):
    def setUp(self):
        self.rounds = {
            "PANEL": dict(vssAndFreezeBlue=[6, 8, 9, 10, 12, 27], releaseFromDaa=29, deadlineExclusiveDaa=34),
            "EXEC": dict(vssAndFreezeBlue=[13, 14, 15, 16, 17, 19], releaseFromDaa=22, deadlineExclusiveDaa=28),
            "ROLE": dict(vssAndFreezeBlue=[35, 83, 99, 115, 131, 140], releaseFromDaa=143, deadlineExclusiveDaa=153),
        }
        self.capacity = {}
        self.rates = {"ROLE": [1] * 4}

    def room(self, count=161, stride=156):
        trace = rows(count)
        return role_room(trace, {i: i for i in range(count)}, self.rounds, self.rates, self.capacity, (stride, 160))

    def test_successor_release_advances_once_per_generation(self):
        for generation in range(4):
            offset = generation * 160
            plan = {name: dict(releaseFromDaa=r["releaseFromDaa"] + offset,
                               deadlineExclusiveDaa=r["deadlineExclusiveDaa"] + offset)
                    for name, r in self.rounds.items()}
            self.assertEqual(activation_window(plan, 160, generation), (160 + offset, 182 + offset))

    def test_successor_cannot_activate_on_first_release(self):
        # Isolate activation from certificate timing by considering a sparse tail.
        trace = rows(320)
        indices = {i: i for i in range(320)}
        plan = {name: dict(vssAndFreezeBlue=[x + 160 for x in r["vssAndFreezeBlue"]],
                           releaseFromDaa=r["releaseFromDaa"] + 160,
                           deadlineExclusiveDaa=r["deadlineExclusiveDaa"] + 160)
                for name, r in self.rounds.items()}
        for daa, status in [(319, "unobservedActivation"), (320, None), (341, None), (342, "lateActivation")]:
            tail = trace + [("tail", 420, 10 + daa, 120000 * 320)]
            self.assertEqual(role_room(tail, indices, plan, self.rates, {}, (160, 160), generation=1), status)

    def test_activation_requires_two_blue_and_a_real_observation(self):
        self.assertIsNone(self.room())
        self.assertEqual(self.capacity["ROLE"], [48, 16, 16, 16])
        self.assertEqual(self.room(stride=155), "noActivationLead")
        self.assertEqual(self.room(160), "unobservedActivation")

    def test_binding_positions_and_release_are_strict(self):
        self.rounds["PANEL"]["vssAndFreezeBlue"][0] = 5
        self.assertEqual(self.room(), "noBindingRoom")
        self.rounds["PANEL"]["vssAndFreezeBlue"][0] = 6
        self.rounds["ROLE"]["releaseFromDaa"] = 140
        self.assertEqual(self.room(), "lateRoleClose")

    def test_cli_visibility_limits_on_certificate_and_activation(self):
        # Publication at 146. Native certificate at 151, CLI at 152.
        # The carrier for 152 is visible at 153; earliest CLI activation is 154.
        def run(end, stride, cli):
            self.rounds["ROLE"]["deadlineExclusiveDaa"] = end
            return role_room(rows(162), {i: i for i in range(162)}, self.rounds, self.rates,
                             self.capacity, (stride, end), parent_carriage=cli)
        self.assertIsNone(run(152, 148, False))
        self.assertEqual(run(152, 148, True), "noSuccessorCertificate")
        self.assertEqual(run(153, 149, True), "noActivationLead")
        self.assertIsNone(run(153, 150, True))

    def test_release_seen_on_last_freeze_block_costs_a_binding_slot(self):
        self.rounds["ROLE"]["releaseFromDaa"] = 144
        self.assertEqual(self.room(), "noSuccessorCertificate")
        self.rounds["ROLE"]["deadlineExclusiveDaa"] = 154
        self.assertIsNone(self.room())

    def test_occupied_slots_do_not_count_as_exclusive_carriers(self):
        def run(*blocked):
            return role_room(rows(162), {i: i for i in range(162)}, self.rounds, self.rates, {},
                             (156, 160), occupied=set(blocked))
        self.assertIsNone(run(1, 145, 146, 147, 153))  # observation, batch, reference, observation, after HCR
        self.assertEqual(run(0), "occupiedRecovery")
        self.assertEqual(run(2), "noBindingRoom")
        for slot in (144, 148, 149, 150, 151, 152):
            self.assertEqual(run(slot), "noSuccessorCertificate")
        self.assertEqual(run(160), "noActivationLead")
        self.rounds["ROLE"]["deadlineExclusiveDaa"] = 155
        self.assertIsNone(run(148, 150))
        self.assertEqual(run(148, 150, 154), "noSuccessorCertificate")

    def test_all_bindings_then_certificate_before_expiry(self):
        self.rounds["ROLE"]["deadlineExclusiveDaa"] = 151
        self.assertEqual(self.room(), "noSuccessorCertificate")
        self.rounds["ROLE"]["deadlineExclusiveDaa"] = 146
        self.assertEqual(self.room(), "noRolePublication")

    def test_separate_role_cannot_supply_missing_paid_positions(self):
        trial = self.rounds, "roleOnly", (156, 160)
        stats = Counter()
        self.assertEqual(assess(rows(161), 0, {}, trial, stats, self.rates, 16, record_slots=True), "timingOnly")
        self.assertEqual(stats["fits_independentMaxima"], 1)
        self.assertNotIn("stageCapacity", stats)
        self.rounds["ROLE"]["vssAndFreezeBlue"][1] -= 1
        assess(rows(161), 0, {}, trial, stats, self.rates, 16, record_slots=True)
        self.assertEqual(stats["fits_independentMaxima"], 1)
        with self.assertRaises(ValueError):
            assess(rows(161), 0, {}, (self.rounds, "other", (156, 160)), stats, self.rates, 16, record_slots=True)

    def test_activation_uses_first_child_at_service_and_excludes_missing_suffix(self):
        sample = [(None, b, d, 0) for b, d in ((10, 1), (12, 1), (13, 2), (16, 3), (18, 3))]
        out = activation_lead(sample, 4, 2, 2)
        self.assertEqual((out["complete"], out["withinLead"]), (2, 1))
        self.assertEqual(out["blue"], dict(min=4, median=6, max=6))
        self.assertEqual(activation_lead(sample, 4, 3, 2)["complete"], 0)
        with self.assertRaises(ValueError):
            activation_lead(sample[:2] + sample[3:], 4, 2, 2)
