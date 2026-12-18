import unittest

from testnet12_mad2_cases import expected, target_label, verify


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
