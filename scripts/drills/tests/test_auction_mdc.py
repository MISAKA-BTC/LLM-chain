import contextlib
import io
import hashlib
import json
import sys
import unittest
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from test_auction_round import h, observations
import auction_mdc as m
import auction_four as collector

POLICY = dict(base_7_days=7_000_000*100_000_000, supply_limit=2**64-1,
              max_events=0, maturity_daa=2)


class FirstBurn(unittest.TestCase):
    def setUp(self):
        self.a, self.b = observations()
        self.close = self.b["observations"][0]["order"]
        self.history = [h(i) for i in [50, 51, 55, 56, 57, 58, 59]]
        self.views = {h(51): self.a["observations"][0]["order"], h(56): self.close}
        for i in range(56, 59):
            view = deepcopy(self.close)
            view.update(selected=h(i), root=h(i+100), committedBy=h(i+1), daa=i-43)
            tick = i-53
            view["auction"].update(elapsedMs=tick*m.TICK, period=tick//3)
            row = view["auction"]["mdcTrial"]
            if i >= 57:
                row.update(generated="780", extra=int(i == 58))
                row["available"] += row["extra"]
            self.views[h(i+1)] = view
        self.start = (("stamp", None, None, 2), h(59), h(1), "1"*64)

    def test_weekly_profile_refuses_legacy_or_ambiguous_units(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "profile.json"
            def read(policy):
                raw = json.dumps(dict(version=5, market=dict(mdc=policy))).encode()
                path.write_bytes(raw)
                return m.trial((path, hashlib.sha256(raw).hexdigest()))
            self.assertEqual(read(POLICY), POLICY)
            mixed = dict(POLICY, base_30_days=3_000_000_000_000_000)
            with self.assertRaisesRegex(ValueError, "weekly"):
                read(mixed)
            del mixed["base_7_days"]
            with self.assertRaisesRegex(ValueError, "weekly"):
                read(mixed)

    def run_credit(self, start=None):
        def block(_, key):
            i = self.history.index(key)
            return dict(header=dict(daaScore=12+i-2), verboseData=dict(selectedParentHash=self.history[i-1]))
        conn = Mock()
        conn.call.return_value = {"p2pId": "0"}
        with patch.object(m, "chain_read", return_value=dict(addedChainBlockHashes=self.history[1:])), \
             patch.object(m, "block_read", side_effect=block), \
             patch.object(m, "read_generation", return_value=start or self.start), \
             patch.object(m.subprocess, "check_output", side_effect=lambda cmd, timeout: json.dumps(self.views[cmd[-1]])):
            return m.verify_credit(conn, ["cli"], self.a, self.b, self.start, "0", POLICY)["credit"]

    def test_selected_credit_follows_close_and_does_not_repeat(self):
        result = self.run_credit()
        self.assertEqual((result["before"], result["admitted"], result["generation"]), (h(56), h(57), 4))
        self.assertEqual(result["observations"][-1]["extra"], 1)

    def test_premature_wrong_repeated_and_malformed(self):
        for key, field, value in [(57, "generated", "780"), (59, "generated", "1560"), (59, "extra", 0),
                                  (59, "expired", "1"), (59, "reserved", 1), (59, "issued7d", True),
                                  (59, "remainderFifths", 1), (59, "available", 0)]:
            row = self.views[h(key)]["auction"]["mdcTrial"]
            old = row[field]
            row[field] = value
            with self.subTest(key=key, field=field), self.assertRaises(ValueError):
                self.run_credit()
            row[field] = old

    def test_import_and_reorg(self):
        with self.assertRaises(ValueError):
            self.run_credit((("stamp", None, None, 3), *self.start[1:]))
        self.views[h(58)]["selected"] = h(500)
        with self.assertRaises(ValueError):
            self.run_credit()

    def test_expiry_and_monthly_limit(self):
        view = self.views[h(59)]
        row = view["auction"]["mdcTrial"]
        view["auction"].update(elapsedMs=725*m.TICK, period=241)
        a = POLICY["base_7_days"]
        base = (726*a)//m.WEEK - (725*a)//m.WEEK
        row.update(base=base, extra=0, expired="780", available=base)
        self.assertEqual(m.check_view(view, POLICY, 975, 4)["expired"], 780)
        row.update(issued=5*a+1, issued7d=5*a+1, reserved7d=5*a+1)
        with self.assertRaises(ValueError):
            m.check_view(view, POLICY, 975, 4)

    def test_exhaust_base_before_using_extra(self):
        view = self.views[h(59)]
        row = view["auction"]["mdcTrial"]
        row.update(issued=row["base"]+1, issued7d=row["base"]+1, reserved7d=row["base"]+1,
                   available=0, used="1")
        self.assertEqual(m.check_view(view, POLICY, 975, 4)["used"], 1)
        row["available"] = 1
        with self.assertRaises(ValueError):
            m.check_view(view, POLICY, 975, 4)

    def test_current_credit_requires_distinct_base_issuance(self):
        view = self.views[h(59)]
        row = view["auction"]["mdcTrial"]
        for issued in (1, row["base"]):
            row.update(issued=issued, issued7d=issued, reserved7d=issued, available=0, used="1")
            with self.subTest(issued=issued), self.assertRaisesRegex(ValueError, "cannot share"):
                m.check_view(view, POLICY, 975, 4)
        # Issuing one base atom cannot erase the rest of the current budget.
        row.update(issued=1, issued7d=1, reserved7d=1, used="0")
        with self.assertRaisesRegex(ValueError, "outside budget"):
            m.check_view(view, POLICY, 975, 4)
        row["available"] = row["base"]
        m.check_view(view, POLICY, 975, 4)
        row["available"] = 0
        m.check_view(view, dict(POLICY, supply_limit=1), 975, 4)

    def test_previous_slice_cannot_reuse_this_ticks_base(self):
        view = self.views[h(59)]
        row = view["auction"]["mdcTrial"]
        view["auction"].update(elapsedMs=6*m.TICK, period=2)
        policy = dict(POLICY, base_7_days=10*m.WEEK)
        row.update(base=10, extra=1, used="1", available=1, issued=11, issued7d=11, reserved7d=11)
        with self.assertRaises(ValueError):
            m.check_view(view, policy, 975, 4)
        row.update(issued=21, issued7d=21, reserved7d=21)
        m.check_view(view, policy, 975, 4)

    def test_credit_cannot_advance_without_new_issuance_or_reverse_inside_a_tick(self):
        prior = self.views[h(58)]["auction"]
        final = self.views[h(59)]["auction"]
        final.update(elapsedMs=prior["elapsedMs"]+1)
        final["mdcTrial"].update(extra=0, available=prior["mdcTrial"]["base"])
        self.run_credit()
        prior["elapsedMs"] += 2
        with self.assertRaisesRegex(ValueError, "reversed"):
            self.run_credit()
        final["elapsedMs"] = 5*m.TICK
        total = final["mdcTrial"]["base"]+1
        prior["mdcTrial"].update(issued=total, issued7d=total, reserved7d=total, available=0)
        final["mdcTrial"].update(issued=total, issued7d=total, reserved7d=total, available=0, extra=1, used="1")
        with self.assertRaisesRegex(ValueError, "reversed"):
            self.run_credit()

    def test_first_burn_across_mixed_usage_and_window_retirement(self):
        # Independently keep the actual award timestamps. Check both sides of
        # the left end of the window, including when rounding changes the base.
        from collections import deque

        for burn in (1, 975, 100_003):
            policy = dict(POLICY, base_7_days=10*m.WEEK + 137)
            generated, rem = divmod(4*burn, 5)
            issued = used = expired = paid = 0
            history = deque()
            view = deepcopy(self.views[h(59)])
            snap = view["auction"]
            for k in range(m.WEEK + m.DAY + 2):
                ms = k*m.TICK + (m.TICK - 1 if k < m.WEEK else 0)
                while history and history[0][0] <= ms - m.WEEK*m.TICK:
                    paid -= history.popleft()[1]
                base = ((k+1)*policy["base_7_days"])//m.WEEK - (k*policy["base_7_days"])//m.WEEK
                due = generated*k//m.DAY - generated*(k-1)//m.DAY if 1 <= k <= m.DAY else 0
                extra = min(due, 4*base)
                demand = (0, base-1, base, base+1, base+extra)[k % 5]
                award = min(demand, base+extra)
                history.append((ms, award))
                issued += award
                paid += award
                debit = max(0, award-base)
                used += debit
                snap.update(elapsedMs=ms, period=k//3)
                snap["mdcTrial"].update(base=base, extra=extra, generated=str(generated), remainderFifths=rem,
                    expired=str(expired), used=str(used), issued=issued, issued7d=paid, reserved7d=paid,
                    available=base+extra-award)
                m.check_view(view, policy, burn, 0)
                expired += due-debit
            self.assertEqual(used + expired, generated)

    def test_cli_requires_four_identical_credit_histories(self):
        with TemporaryDirectory() as path:
            args = ["auction_four.py", "--cli", "misaka", "--genesis", h(1), "--params", "1"*64,
                    "--order", h(53), "--order", h(54), "--paid-devnet-profile", "a", "b", "c",
                    "--gc2-isolated-profile", "d", "e", "--minimal-gc2-activation", "f", "g",
                    "--verify-credit"]
            for name, data in [("open", self.a), ("close", self.b)]:
                file = Path(path)/name
                file.write_text(json.dumps(data))
                args.append(str(file))
            for i in range(4):
                args.extend(["--peer", str(1000+i), str(2000+i)])

            def read(options, pair):
                self.assertIs(options.verify_credit, True)
                self.assertEqual(options.mdc, POLICY)
                return dict(peer=str(pair[0]-1000), credit=dict(generation=4+int(bad and pair[0]==1003)))

            with patch.object(sys, "argv", args), patch.object(collector, "trial", return_value=POLICY), \
                 patch.object(collector, "collect", side_effect=read), contextlib.redirect_stdout(io.StringIO()) as out:
                bad = False
                collector.main()
                self.assertEqual(json.loads(out.getvalue())["stage"], "credit")
                bad = True
                with self.assertRaisesRegex(ValueError, "inconsistent credit"):
                    collector.main()

    def test_version_pin(self):
        with TemporaryDirectory() as path:
            file = Path(path)/"policy.json"
            for version in (4, 5):
                file.write_text(json.dumps(dict(version=version, market=dict(mdc=POLICY))))
                pin = hashlib.sha256(file.read_bytes()).hexdigest()
                with self.assertRaises(ValueError):
                    m.trial((file, "0"*64))
                if version == 5:
                    self.assertEqual(m.trial((file, pin)), POLICY)
                else:
                    with self.assertRaises(ValueError):
                        m.trial((file, pin))


if __name__ == "__main__":
    unittest.main()
