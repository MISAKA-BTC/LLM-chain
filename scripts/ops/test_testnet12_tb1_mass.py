from unittest import TestCase

import testnet12_tb1_mass as m


class OrdinaryMass(TestCase):
    def test_contextual_selector_cost_and_profile(self):
        row = dict(court=[34000, 34000], transport=False, lifecycle=0, txs=[["id", 90, 35, 80, 90]])
        self.assertEqual(m.costs(row), [35, 80, 90])
        for bad in (dict(lifecycle=2), dict(transport=True), dict(court=None), dict(txs=[["id", 90, 35, 80, 80]])):
            with self.assertRaises(ValueError):
                m.costs(row | bad)

    def test_complete_windows_exclude_partial_boundary_scores(self):
        trace = [("id", i, i//2, 0) for i in range(88)]
        rows = [[0, 0, 0]] * len(trace)
        rows[5] = [10, 10, 14]
        case = m.co_pack(trace, rows, [499990, 499990])
        self.assertEqual((case["columnFit"], case["selectorFit"]), (88, 87))
        self.assertEqual(case["windows42Daa"], dict(count=1, minimum=83, maximum=83))

    def test_simultaneous_court_limits(self):
        for count, sends, spare in ((1, 2, 13404), (1, 3, -16908), (2, 0, -91944)):
            fixed = [x+count*y+sends*z for x, y, z in zip((100000, 260000), m.COURT, m.SEND)]
            case = m.co_pack([("id", 1, 1, 0)], [[0, 0, 0]], fixed)
            self.assertEqual(case["emptyResidual"][1], spare)
            self.assertEqual(case["selectorFit"], int(spare >= 0))

    def setup_slots(self, *, taken=(), jump=False, service=8, cost=0):
        proposal = dict(rounds={"PANEL": dict(vssAndFreezeBlue=[106])}, validFromDaa=10,
                        deadlineExclusiveDaa=11, serviceUntilExclusive=10+service)
        rows = [("id", 100+i+int(jump and i > 0), 10+i, 0) for i in range(7)]
        report = dict(daaWindows=[dict(stage="recovery", minimum=m.recovery.carrier_load(1, 26121))],
                      fourOperationalKeyBindings=dict(payloadBytesPerRecord=33964))
        loads = [[0, 0, 0]]*7
        loads[2] = [0, 0, cost]
        return m.initial(rows, loads, [int(i in taken) for i in range(7)], proposal, report, [90199, 226596], 100)

    def test_lifecycle_and_selected_child_gap(self):
        self.assertEqual(self.setup_slots(taken=[1]), dict(allFive=1, incomplete=6))
        self.assertEqual(self.setup_slots(taken=[0])["noRecovery"], 1)
        for i in range(2, 6):
            self.assertEqual(self.setup_slots(taken=[i])["missingKey"], 1)

    def test_exclusive_end_and_selector_limit(self):
        self.assertEqual(self.setup_slots(service=5)["missingKey"], 2)
        self.assertGreater(self.setup_slots(jump=True)["missingKey"], 0)
        self.assertEqual(self.setup_slots(cost=107584)["allFive"], 1)
        self.assertEqual(self.setup_slots(cost=107585)["missingKey"], 1)
