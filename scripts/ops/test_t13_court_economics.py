import json
import math
import unittest

from t13_court_economics import AXES, PPM, STEPS, compare, digest, economic_line, lower_ppm


def fixture():
    group = ["v", "r", "coalition", "load", "coin"]
    draws = [f"sample{i}" for i in range(100)]
    limits = dict(group=group, minimumRecovered=100, principal=104, seniorClaims=1, parallelClaims=1,
                  sharedPrincipal=1, uncollectable=1, otherReturns=0, returnUpper=40, reward=10,
                  doubleUse=0, external=0, market=0, censorship=0, savedCosts=4,
                  boundsComplete=True, disjointAccounting=True, boundsDigest="costs", draws=draws)
    plan = dict(network="isolated", genesis="g", candidate="v1", profile="GC2CRT03", implementation="x",
                period="t", limitsDigest="limits", feesDigest="fees", controlDigest="control",
                samplingDigest="prior", actors=list("abcdefghijk"), commonControl=[],
                completeControlEvidence=True, stricterConditionsMet=True, miner=["a"], g14=["b"],
                gateC=["c", "d"], operators=["e"], developers=["f"], capableMonitors=["g", "h"],
                members={"coalition": ["a", "d"]}, quorum=2, bounds=[limits])
    plan.update({axis: [value] for axis, value in zip(AXES, group)})
    trials = [dict(draw=x, cause=x, evidence="record-" + x, actualRecovery=100, **dict.fromkeys(STEPS, True))
              for x in draws]
    return plan, [dict(group=group, independent=True, representative=True, trials=trials)]


def report(plan, observations, reviews=()):
    raw = json.dumps(plan).encode()
    return compare(raw, digest(raw), json.dumps(observations).encode(), list(reviews))


class CourtEconomics(unittest.TestCase):
    def test_inclusive_exact_bound_and_adjacent_integer(self):
        self.assertEqual(lower_ppm(1, 1, 1), 50_000)
        self.assertEqual(lower_ppm(100, 0, 2), 0)
        for n, k, d in [(100, 1, 5), (100, 51, 1), (100, 97, 2), (110, 110, 16)]:
            bound = lower_ppm(n, k, d)
            for p in [bound, bound + 1]:
                numerator = sum(math.comb(n, i) * p**i * (PPM-p)**(n-i) for i in range(k, n+1))
                self.assertEqual(numerator * 20 * d <= PPM**n, p == bound)

    def test_two_independent_reports_must_match_the_exact_dataset(self):
        plan, obs = fixture()
        first = report(plan, obs)
        self.assertEqual(first["result"], "HOLD")
        refs = {k: v for k, v in first.items() if k.endswith("Sha256")}
        reviews = [dict(actor=a, independentlyRecomputed=True, **refs) for a in ("i", "j")]
        self.assertEqual(report(plan, obs, reviews)["result"], "MATCHED_ARITHMETIC_ONLY")
        obs[0]["trials"][0].pop("includedOnTime")
        self.assertEqual(report(plan, obs)["strata"][0]["k"], 99)
        with self.assertRaises(ValueError):
            report(plan, obs, reviews)

    def test_control_transitivity_repeated_cause_and_missing_stratum_hold(self):
        for edges in [[["a", "k"], ["k", "b"]], [["c", "d"]], [["g", "h"]]]:
            plan, obs = fixture()
            plan["commonControl"] = edges
            with self.assertRaises(ValueError):
                report(plan, obs)
        plan, obs = fixture()
        obs[0]["trials"][1]["cause"] = "sample0"
        with self.assertRaises(ValueError):
            report(plan, obs)
        with self.assertRaises(ValueError):
            report(plan, [])

    def test_currency_repeats_the_original_four_axes_without_conversion(self):
        plan, obs = fixture()
        plan["currencies"].append("second")
        plan["bounds"].append(dict(plan["bounds"][0], group=[*plan["bounds"][0]["group"][:-1], "second"],
                                   reward=1000))
        obs.append(dict(obs[0], group=plan["bounds"][1]["group"]))
        rows = report(plan, obs)["strata"]
        self.assertEqual([r["pPpm"] for r in rows], [lower_ppm(100, 100, 1)] * 2)
        self.assertEqual([r["eligible"] for r in rows], [True, False])
        plan["profile"] = "legacy"
        with self.assertRaises(ValueError):
            report(plan, obs)

    def test_currencies_do_not_create_independent_draws_from_one_cause(self):
        plan, obs = fixture()
        plan["currencies"].append("second")
        group = [*plan["bounds"][0]["group"][:-1], "second"]
        bounds = dict(plan["bounds"][0], group=group, draws=list(plan["bounds"][0]["draws"]))
        plan["bounds"].append(bounds)
        second = [dict(trial) for trial in obs[0]["trials"]]
        obs.append(dict(obs[0], group=group, trials=second))
        second[0]["actualRecovery"] = 0
        self.assertEqual([r["k"] for r in report(plan, obs)["strata"]], [100, 99])
        second[0]["cause"] = "new-cause"
        with self.assertRaisesRegex(ValueError, "currency changed"):
            report(plan, obs)
        bounds["draws"][0] = second[0]["draw"] = "new-draw"
        self.assertEqual(len(report(plan, obs)["strata"]), 2)
        second[0]["cause"] = "sample0"
        with self.assertRaisesRegex(ValueError, "currency changed"):
            report(plan, obs)

    def test_same_sample_cannot_move_to_another_role_on_currency_change(self):
        plan, obs = fixture()
        plan["currencies"].append("second")
        plan["roles"].append("other")
        for role, currency, prefix in (("r", "second", "a"), ("other", "coin", "b"), ("other", "second", "sample")):
            group = ["v", role, "coalition", "load", currency]
            draws = [f"{prefix}{i}" for i in range(100)]
            plan["bounds"].append(dict(plan["bounds"][0], group=group, draws=draws))
            trials = [dict(t, draw=d, cause=d) for t, d in zip(obs[0]["trials"], draws)]
            obs.append(dict(obs[0], group=group, trials=trials))
        with self.assertRaisesRegex(ValueError, "currency changed"):
            report(plan, obs)

    def test_zero_margin_and_understated_coalition_returns_fail(self):
        line = fixture()[0]["bounds"][0]
        line.update(reward=50)
        self.assertFalse(economic_line(line, 900_000)["positiveMargin"])
        line.update(reward=49)
        self.assertTrue(economic_line(line, 900_000)["positiveMargin"])
        line.update(minimumRecovered=101, principal=105)
        with self.assertRaises(ValueError):
            economic_line(line, 900_000)
