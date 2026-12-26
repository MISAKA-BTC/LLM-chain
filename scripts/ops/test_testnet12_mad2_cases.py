import unittest

from testnet12_mad2_cases import expected, prior_names, target_label, verify


def sample(target, cases):
    n = len(cases)
    return (f"     Running {target_label(target)} (/target/debug/deps/{target}-0123456789abcdef)\n"
            f"running {n} tests\n" + "".join(f"test {case} ... ok\n" for case in cases)
            + f"test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.25s\n")


class EnrollmentCoverage(unittest.TestCase):
    def test_node_target_is_separate(self):
        cases = expected("node")["kaspad_lib"]
        log = sample("kaspad_lib", cases)
        self.assertEqual(verify("node", log.encode())["passedByTarget"], {"kaspad_lib": 26})
        for change in (log + log, log.replace("src/lib.rs", "src/main.rs"),
                       log.replace(" ... ok", " ... ignored", 1), log + "error: build failed\n",
                       log.replace(cases[0], cases[1]), log.replace("26 passed", "25 passed"),
                       sample("kaspad_lib", cases[:-1]), log.split("test result:")[0]):
            with self.assertRaises(ValueError):
                verify("node", change.encode())

    def test_cli_requires_library_and_executable(self):
        cases = expected("cli")
        a, b = cases["misaka_cli"], cases["misaka"]
        lib, exe = sample("misaka_cli", a), sample("misaka", b)
        self.assertEqual(verify("cli", (exe + lib).encode())["passedByTarget"], {"misaka_cli": 4, "misaka": 43})
        for change in (lib, exe, lib + exe + lib, lib.replace(a[0], b[0]) + exe.replace(b[0], a[0]),
                       lib + exe.replace(" ... ok", " ... FAILED", 1), lib + exe.replace("running 43", "running 42")):
            with self.assertRaises(ValueError):
                verify("cli", change.encode())

    def test_recovery_delta_is_a_disjoint_supplement(self):
        prior = prior_names()
        self.assertEqual(len(prior), 238)
        all_cases, delta = set(), set()
        for kind in ("node", "cli", "remote", "core"):
            cases = expected("resume-" + kind)
            raw = "".join(sample(target, names) for target, names in cases.items())
            verify("resume-" + kind, raw.encode())
            all_cases.update(*cases.values())
            if kind != "node":
                delta.update(*expected("delta-" + kind).values())
        self.assertEqual((len(all_cases), len(delta), len(prior | delta)), (73, 35, 273))
        self.assertEqual(delta, all_cases - prior)

    def test_delta_cannot_attest_full_cli_recovery(self):
        cases = expected("delta-cli")
        raw = "".join(sample(target, names) for target, names in cases.items()).encode()
        result = verify("delta-cli", raw)
        self.assertEqual(result["passedByTarget"], {"misaka_cli": 6, "misaka": 19})
        self.assertEqual(len(result["priorInventories"]), 2)
        with self.assertRaises(ValueError):
            verify("resume-cli", raw)

    def test_wire_scope_replaces_remote_without_repeating_tests(self):
        target = "misaka_palw_remote"
        names = expected("wire-remote")[target]
        earlier = expected("resume-remote")[target]
        self.assertEqual(earlier, expected("delta-remote")[target])
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(set(names) - set(earlier),
                         {"template::tests::wire_facts_parse_strictly_and_a_header_becomes_the_observation_it_digests_as"})
        self.assertTrue(set(earlier) < set(names))
        self.assertEqual(verify("wire-remote", sample(target, names).encode())["passedByTarget"], {target: 9})
        with self.assertRaises(ValueError):
            verify("wire-remote", sample(target, earlier).encode())

    def test_remote_batch_requires_the_wrpc_executable_and_the_driver(self):
        cases = expected("combined-remote")
        library = sample("misaka_palw_remote", cases["misaka_palw_remote"])
        binary = sample("palw_remote_miner", cases["palw_remote_miner"])
        self.assertEqual(verify("combined-remote", (library+binary).encode())["passedByTarget"],
                         dict(misaka_palw_remote=28, palw_remote_miner=4))
        for log in (library, binary, library+binary.replace("bin/palw-remote-miner.rs", "lib.rs"),
                    library+binary+binary, library+binary.replace("producer_authorization", "other")):
            with self.assertRaises(ValueError):
                verify("combined-remote", log.encode())

    def test_combined_batches_preserve_the_previous_suite_and_run_each_case_once(self):
        from testnet12_mad2_cases import (
            CUTS, CUTS_SHA, INVENTORY, LINUX_SHA, MERGE, MERGE_SHA, PHASE, PHASE_SHA,
            QUORUM, QUORUM_SHA, REJOIN, REJOIN_SHA, RESTART, RESTART_SHA, ROLE, ROLE_SHA,
            TEMPLATE, TEMPLATE_SHA, pinned,
        )
        base = pinned(INVENTORY.with_name("linux-scope-286.json"), LINUX_SHA)
        combined = set(base["wallet"] + base["regression"])
        old = set(combined)
        for target in ("cli", "node", "core", "remote", "consensus"):
            kind = "combined-" + target
            rows = expected(kind)
            for name, cases in rows.items():
                self.assertEqual(cases, sorted(set(cases)))
                self.assertFalse(combined.intersection(cases))
                combined.update(cases)
                for source in ("resume-" + target, "wire-remote" if target == "remote" else target):
                    if source == "core" or target == "consensus":
                        continue
                    previous = set(expected(source).get(name, []))
                    self.assertTrue(previous <= old.union(cases))
            log = "".join(sample(name, cases) for name, cases in rows.items())
            result = verify(kind, log.encode())
            self.assertEqual(result["priorInventories"], [LINUX_SHA])
            with self.assertRaises(ValueError):
                verify(kind, log.replace(" ... ok", " ... ignored", 1).encode())
        for name, cases in pinned(ROLE, ROLE_SHA)["targets"].items():
            self.assertTrue(set(cases) <= combined)
        for name, cases in pinned(QUORUM, QUORUM_SHA)["targets"].items():
            self.assertTrue(set(cases) <= combined)
        for cases in pinned(RESTART, RESTART_SHA)["targets"].values():
            self.assertTrue(set(cases) <= combined)
        for cases in pinned(CUTS, CUTS_SHA)["targets"].values():
            self.assertTrue(set(cases) <= combined)
        for cases in pinned(MERGE, MERGE_SHA)["targets"].values():
            self.assertTrue(set(cases) <= combined)
        for cases in pinned(REJOIN, REJOIN_SHA)["targets"].values():
            self.assertTrue(set(cases) <= combined)
        for cases in pinned(TEMPLATE, TEMPLATE_SHA)["targets"].values():
            self.assertTrue(set(cases) <= combined)
        self.assertEqual(len(combined), 327)
        self.assertEqual(len(combined), pinned(PHASE, PHASE_SHA)["combinedDistinct"])
        self.assertTrue(prior_names() < combined)

    def test_exclusive_consensus_replaces_previous_group_only_on_next_source(self):
        from testnet12_mad2_cases import EXCLUSIVE, EXCLUSIVE_SHA, INVENTORY, LINUX_SHA, PHASE_SHA, pinned
        record = pinned(EXCLUSIVE, EXCLUSIVE_SHA)
        self.assertEqual(record["basePhaseSha256"], PHASE_SHA)
        target = "kaspa_consensus"
        previous = expected("combined-consensus")[target]
        kind = "exclusive-consensus"
        cases = expected(kind)[target]
        self.assertEqual(cases, sorted(set(cases)))
        self.assertTrue(set(previous) < set(cases))
        self.assertEqual(len(cases)-len(previous), 5)
        self.assertTrue(any(n.endswith("::common_recovery_needs_the_only_lifecycle_slot_even_on_refill") for n in cases))
        self.assertTrue(any(n.endswith("::scratch_read_refusal_cannot_become_an_unknown_parent") for n in cases))
        log = sample(target, cases).encode()
        self.assertEqual(verify(kind, log)["replaces"], "combined-consensus")
        with self.assertRaises(ValueError):
            verify(kind, sample(target, previous).encode())
        with self.assertRaises(ValueError):
            verify("combined-consensus", log)
        base = pinned(INVENTORY.with_name("linux-scope-286.json"), LINUX_SHA)
        all_cases = base["wallet"] + base["regression"] + cases
        for other in ("cli", "core", "node", "remote"):
            for rows in expected("combined-"+other).values():
                all_cases.extend(rows)
        self.assertEqual(len(all_cases), len(set(all_cases)))
        self.assertEqual(len(all_cases), record["combinedDistinct"])
