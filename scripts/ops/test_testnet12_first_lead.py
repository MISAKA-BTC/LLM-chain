"""Migration census fixtures. These never sign or install a profile."""
from copy import deepcopy
from unittest import TestCase

from testnet12_first_lead import candidate


class Census(TestCase):
    def setUp(self):
        self.prior = dict(genesis="55"*64, params="44"*32, schedule="33"*32)
        self.roster = [f"{n:02x}"*64 for n in range(1, 8)]
        self.snapshot = dict(
            point=dict(block="aa"*64, daa=33099, blue=132997),
            budget=dict(tipBlock="aa"*64, epoch=dict(index=20), nextAllocationEpochDaa=33520),
            allocation=dict(tipBlock="aa"*64, assigned=True, bondActive=True, effective=[], sequence=1,
                            pendingSinceEpoch=19, pendingPromotionEpoch=21, pendingPromotionDaa=33520,
                            pending=[dict(model=self.roster[1], amountSompi=12345)]),
            models={m: dict(marketExists=i < 2, effectiveAdmissionYes=i < 2, miningAuthorized=i < 2,
                            selectedEpochAllocation=None) for i, m in enumerate(self.roster)},
            opening=[dict(model=m, block=f"{20-i:02x}"*64, daa=32500-i, blue=131799-i, generation=1,
                          tags=["4d41443251433033"]) for i, m in enumerate(self.roster[:2])])

    def observations(self):
        return [(dict(self.prior, peer=str(i), importEpoch=1), deepcopy(self.snapshot)) for i in range(4)]

    def test_order_is_selected_history_not_roster(self):
        rule = candidate(self.observations(), self.roster, self.prior)
        self.assertEqual(rule['activation_daa'], 33199)
        self.assertEqual(rule['openings'], [[131798, '13'*64], [131799, '14'*64]] + [None]*5)
        self.snapshot['opening'].reverse()
        self.assertEqual(rule, candidate(self.observations(), self.roster, self.prior))

    def test_no_forecast_on_unconfirmed_or_changed_history(self):
        for key, value in [('sequence', 2), ('effective', [1]), ('pendingPromotionDaa', 33519)]:
            snap = deepcopy(self.snapshot)
            snap['allocation'][key] = value
            with self.assertRaises(ValueError):
                candidate([(p, snap) for p, _ in self.observations()], self.roster, self.prior)
        obs = self.observations()
        obs[0][1]['point']['block'] = 'bb'*64
        with self.assertRaises(ValueError):
            candidate(obs, self.roster, self.prior)
        for field in ('late', 'missing', 'duplicate'):
            sample = self.observations()
            for _, s in sample:
                if field == 'late':
                    s['point']['daa'] = 33420
                elif field == 'missing':
                    s['opening'].pop()
                else:
                    s['opening'][0]['block'] = s['opening'][1]['block']
            with self.assertRaises(ValueError):
                candidate(sample, self.roster, self.prior)

    def test_four_matching_invalid_censuses_are_rejected(self):
        for fault in ("generation", "tags", "order", "same_block", "duplicate_part"):
            with self.subTest(fault=fault):
                snap = deepcopy(self.snapshot)
                late, early = snap["opening"]
                if fault == "generation":
                    early["generation"] = True
                elif fault == "tags":
                    early["tags"] = "prefix4d41443251433033"
                elif fault == "order":
                    late["daa"] = early["daa"] - 1
                elif fault == "same_block":
                    late.update(blue=early["blue"], block=early["block"])
                else:
                    snap["allocation"]["pending"] *= 2
                with self.assertRaises(ValueError):
                    candidate([(p, snap) for p, _ in self.observations()], self.roster, self.prior)
