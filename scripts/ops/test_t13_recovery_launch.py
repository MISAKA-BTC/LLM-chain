"""Use all launch paths without generating a key, signature or payment."""
import unittest
from t13_recovery_argv import example
from t13_recovery_launch import check_launch, rows_for_launch


def fixture():
    rows, paths = example()
    plan = {"recovery": [], "seats": [[], [], [], []], "topups": []}
    order = {"recovery": [], "seats": [[], [], [], []], "topups": []}
    for route, row in zip(paths, rows):
        if route == "key pubkey":
            continue
        if route.startswith("wallet "):
            plan["topups"].append(row)
            order["topups"].append(route)
            continue
        if route.endswith("recovery") or (route.endswith("submit-paid-hex64") and row[-1] == "funded"):
            plan["recovery"].append(row)
            order["recovery"].append(route)
            continue
        for i in range(4):
            if "--seat" in row and row[row.index("--seat") + 1] != str(i):
                continue
            if route.endswith("submit-paid-hex64") and row[-1] != f"keys{i}":
                continue
            r = row.copy()

            def set_opt(flag, value):
                r[r.index(flag)+1] = f"seat{i}/{value}"

            if "enrollment" in route:
                set_opt("--mandate", "mandate")
                set_opt("--duty-policy", "signed-duty")
                if "--role" in row:
                    role = r[r.index("--role")+1]
                    r[r.index("--approved")+1] = f"{i+1:02x}" * 64
                    set_opt("--seed", role)
                    set_opt("--approval-out", role + ".approval")
            elif route.endswith("prepare-tb1-keys") or route.endswith("prove-tb1-keys"):
                set_opt("--custody", "custody")
            elif route.endswith("bind-tb1-keys"):
                set_opt("--owner-seed", "owner")
            elif route.startswith("palw "):
                if "--kind" in r:
                    kind = r[r.index("--kind")+1]
                    set_opt("--out" if "--out" in r else "--input", kind)
                else:
                    set_opt("--prepared", "operation-policy" if route.endswith(" sign") else "duty-keys")
                    if "--role" in r:
                        role = r[r.index("--role")+1]
                        set_opt("--key-file", role)
                        set_opt("--out", role + ".part")
                    elif "--owner-part" in r:
                        for role in ("owner", "worker"):
                            set_opt("--" + role + "-part", role + ".part")
                        set_opt("--out", "signed-duty")
                    else:
                        set_opt("--out", "signed-operation")
            plan["seats"][i].append(r)
            order["seats"][i].append(route)
    return plan, order["recovery"] + sum(order["seats"], []) + order["topups"]


class Launch(unittest.TestCase):
    def test_full_inventory(self):
        plan, routes = fixture()
        self.assertEqual(len(rows_for_launch(plan)), len(routes))
        self.assertEqual(check_launch(plan, routes), {"seats": 4, "fundingFiles": 5, "predecessors": 4, "topups": 1})

    def test_no_profile_overrides_in_equals_form(self):
        for opt in ("--palw-drill-genesis-salt", "--override-params-file", "--paid-devnet-profile"):
            plan, routes = fixture()
            plan["recovery"][0].insert(0, opt + "=other")
            with self.subTest(opt=opt), self.assertRaises(ValueError):
                check_launch(plan, routes)

    def test_wrong_or_duplicate_handoff(self):
        for group, flag, other in [
            ("recovery", "--readiness", "other"), ("recovery", "--network", "testnet-12"),
            ("seats", "--proofs-file", "proofs2"), ("seats", "--seat", "2"),
            ("seats", "--funding", "funding"), ("seats", "--owner-part", "wrong"),
            ("seats", "--owner-seed", "wrong"), ("seats", "--approved", "01" * 64),
            ("seats", "--approval-out", "seat1/worker.approval"), ("topups", "--amount", "0.1"),
        ]:
            plan, routes = fixture()
            rows = plan[group][1] if group == "seats" else plan[group]
            row = next(r for r in rows if flag in r)
            row[row.index(flag)+1] = other
            with self.subTest(flag=flag), self.assertRaises(ValueError):
                check_launch(plan, routes)


if __name__ == "__main__":
    unittest.main()
