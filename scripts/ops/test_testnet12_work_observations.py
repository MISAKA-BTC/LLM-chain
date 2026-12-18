import unittest

from testnet12_work_observations import compare, observations


class ObservationTests(unittest.TestCase):
    def setUp(self):
        src, target, parent, base = (letter * 128 for letter in "abcd")
        self.base = base
        self.trace = [(parent, 5, 7, 1), (target, 6, 8, 2)]
        self.blocks = {
            parent: {},
            target: dict(selectedParentHash=parent, header=dict(daaScore=8),
                         mergeSetBluesHashes=[parent], mergeSetRedsHashes=[src]),
            src: dict(selectedParentHash=parent, blockKind="FALLBACK",
                      header=dict(daaScore=7, palwCommitment=bytes(134)+bytes.fromhex(base))),
        }
        suffix = (f"reason=model_mining_authorized_at_cut class={base} class_status=active common_admission=true "
                  "protocol_cut=Some(24618) mining_authorization=denied consensus_error=FrozenClass")
        self.dropped = (f"Block {src} is disqualified from virtual chain (PALW state): class {base} "
                        f"is frozen scope=candidate origin=own-block parent={parent} daa=7")
        self.own = (f"PALW: own work refused scope=candidate origin=own-block stage=fold source={src} "
                    f"color=self target={src} parent={parent} daa=7 {suffix}")
        self.merged = (f"PALW: merged work refused scope=candidate origin=merge stage=fold source={src} "
                       f"color=genuine-red target={target} parent={parent} daa=8 {suffix}")

    def check(self, *lines):
        return compare("\n".join(lines), self.base, self.blocks, self.trace)

    def test_pair_and_confirmed_color(self):
        r = self.check(self.dropped, self.own, self.merged)
        self.assertEqual(r["ownInWindow"], 1)
        self.assertEqual(r["confirmed"], {"genuine-red": 1})
        self.assertEqual(self.check(self.dropped, self.own)["confirmed"], {})

    def test_wrong_daa_color_pair_and_denial(self):
        for wrong in (self.merged.replace("daa=8", "daa=7"), self.merged.replace("genuine-red", "blue"),
                      self.merged.replace("denied", "allowed"), self.own, self.dropped):
            with self.assertRaises(ValueError):
                self.check(wrong)
        with self.assertRaises(ValueError):
            self.check(self.merged, self.merged)

    def test_different_targets_do_not_collapse_to_last_color(self):
        another = self.merged.replace("b"*128, "e"*128).replace("genuine-red", "blue")
        r = self.check(self.merged, another)
        self.assertEqual((r["mergePairs"], r["uniqueSources"]), (2, 1))
        self.assertEqual(r["confirmed"], {"genuine-red": 1})

    def test_heartbeat_is_only_matched_by_full_hash(self):
        line = "[palw-heartbeat-miner] heartbeat #1 " + "b"*128
        self.assertEqual(self.check(line)["beatsInSelected"], 1)
        with self.assertRaises(ValueError):
            observations(line[:-1], self.base)

    def test_carrier_description_is_not_a_second_beat(self):
        line = "[palw-heartbeat-miner] heartbeat #12 " + "b"*128
        carried = line + " carries 1 lifecycle carrier(s)"
        self.assertEqual(self.check(carried, line + " — granted: its mergeset advanced the clock")["observedBeats"], 1)
        for rows in ((carried,), (line, line), (carried, carried, line)):
            with self.assertRaises(ValueError):
                self.check(*rows)
