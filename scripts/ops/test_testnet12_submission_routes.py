import unittest
from testnet12_submission_routes import events, validate_periods


class SubmissionAttribution(unittest.TestCase):
    def setUp(self):
        self.k, self.claim, self.model, self.parent, self.child = [f"{i:02x}"*64 for i in range(1, 6)]
        self.data = {self.k:dict(claim=self.claim, model=self.model, parent=self.parent, daa=23,
                                 child=self.child, childParent=self.parent, childDaa=24, color="blue")}
        self.local = (f"[palw-producer] event work={self.claim[:16]} lane=block stage=SUBMITTED "
                      f"block={self.k} claim={self.claim}")
        self.merge = (f"PALW: merged work refused scope=candidate origin=merge stage=fold source={self.k} color=blue "
                      f"target={self.child} parent={self.parent} daa=24 reason=model_mining_authorized_at_cut "
                      f"class={self.model} class_status=active common_admission=true protocol_cut=Some(24618) "
                      "mining_authorization=denied consensus_error=FrozenClass")

    def test_periods_require_ordered_observations(self):
        trace = [("a", None, 10), ("b", None, 11), ("c", None, 12)]
        validate_periods(trace, "a", dict(block="b", daa=11))
        for start, stop, daa in (("b", "a", 10), ("a", "b", 12), ("a", "x", 11), ("a", "c", 12)):
            with self.assertRaises(ValueError):
                validate_periods(trace, start, dict(block=stop, daa=daa))

    def test_pair(self):
        self.assertEqual(events([self.local]*2, self.data)[self.k], {"producer"})
        for change in (self.local.replace(self.claim, self.child), self.local.replace(self.claim[:16], "fa"*8, 1)):
            with self.assertRaises(ValueError):
                events([change], self.data)

    def test_representatives_only(self):
        for line, tag in [(f"Accepted block {self.k} via submit block", "submit"),
                          (f"Accepted 2 blocks ...{self.k} via relay", "relay"),
                          (f"Accepted 4 blocks ...{self.k}, 3 via relay and 1 via submit block", "submit")]:
            self.assertEqual(events([line], self.data), {self.k:{tag}})

    def test_mismatched_merge(self):
        self.assertEqual(events([self.merge], self.data), {self.k:{"selectedMergeDenied"}})
        for old, new in [(self.parent, self.child), ("daa=24", "daa=23"), ("blue", "genuine-red"), (self.model, self.k)]:
            with self.assertRaises(ValueError):
                events([self.merge.replace(old, new)], self.data)

    def test_unrelated_merge(self):
        self.assertEqual(events([self.merge.replace(self.child, self.claim)], self.data), {})

    def test_own_denial_does_not_establish_origin(self):
        line = (self.merge.replace("merged work", "own work").replace("origin=merge", "origin=own-block")
                .replace("blue", "self").replace(self.child, self.k).replace("daa=24", "daa=23"))
        self.assertEqual(events([line], self.data), {self.k:{"ownDenied"}})
