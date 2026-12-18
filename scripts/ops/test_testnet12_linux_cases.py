import json
from pathlib import Path
import unittest

from testnet12_linux_cases import CHILD, LOOP_CASE, PARENT, TARGETS, target_label, validate, verify


def summary(n):
    return f"test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"


CHILD_LOG = f"running 1 test\ntest {CHILD} ... ok\n" + summary(1)
BLOCK = f"running 1 test\ntest {PARENT} ... startup\n" + CHILD_LOG * 2 + "ok\n" + summary(1)
LOOPBACK = "T12 loopback pages=65 response_protobuf_bytes=542265870 grpc_body_bytes=507228535"
SIZES = [8379690]+[8379693]*16+[8379694]*47+[5964889]
TRACE = "".join(
    f"transport mono_us=55 event=proof_page_decoded stream=123 offset={(i-1)*989} end={min(i*989,64000)} "
    f"page={i} proof_bytes={n} unique={989 if i == 1 else 997} complete={'true' if i == 65 else 'false'} "
    f"compressed=true levels={'[32000, 0, 32000]' if i == 65 else '[]'}\n"
    for i, n in enumerate(SIZES, 1)
)
PAGES = f"running 1 test\ntest {LOOP_CASE} ... transport\n{TRACE}{LOOPBACK}\nok\n" + summary(1)
LOG = BLOCK + PAGES
NAMES = [PARENT, LOOP_CASE]
WALLET = "running 2 tests\ntest a ... ok\ntest b ... ok\n" + summary(2)


class Cases(unittest.TestCase):
    def test_nested(self):
        self.assertEqual(validate(LOG, NAMES), dict(distinct=2, subprocesses=2, groups=2, pages=65,
                                                     responseProtobufBytes=542265870, grpcBodyBytes=507228535))

    def test_wallet(self):
        self.assertEqual(validate(WALLET, ["a", "b"], wallet=True)["distinct"], 2)

    def test_measurement_position(self):
        moved = LOG.replace(LOOPBACK + "\n", "")
        for bad in (moved + LOOPBACK + "\n", moved.replace("startup\n", f"startup\n{LOOPBACK}\n")):
            with self.assertRaises(ValueError):
                validate(bad, NAMES)
        validate(LOG.replace("transport\n", ""), NAMES)

    def test_cargo_scope(self):
        scope = (Path(__file__).resolve().parents[2]/"docs/evidence/palw/testnet12-fence-30835-rc1/linux-scope-286.json").read_bytes()
        log = ""
        for target, prefixes in TARGETS.items():
            names = [s for s in json.loads(scope)["regression"] if s.split("::", 1)[0] in prefixes]
            log += f"     Running {target_label(target)} (/build/debug/deps/{target}-abcd1234abcd1234)\n"
            log += f"running {len(names)} tests\n"
            for name in names:
                result = {PARENT: "startup\n" + CHILD_LOG*2 + "ok", LOOP_CASE: TRACE + LOOPBACK + "\nok"}.get(name, "ok")
                log += f"test {name} ... {result}\n"
            log += summary(len(names))
        def check(text):
            return verify(scope, "regression", text.encode())
        self.assertEqual(check(log)["distinct"], 101)
        for bad in (log + "running 0 tests\n" + summary(0), log.replace("kaspa_wallet_core-", "kaspa_p2p_lib-"),
                    log.replace("src/lib.rs", "src/main.rs", 1), log.replace("kaspa_consensus-", "unknown-"),
                    log.replace("kaspa_consensus-", "swap-").replace("kaspa_consensus_core-", "kaspa_consensus-")
                    .replace("swap-", "kaspa_consensus_core-")):
            with self.assertRaises(ValueError):
                check(bad)

    def test_variable_stream_and_compressed_length(self):
        changed = LOG.replace("stream=123 ", "stream=784 ").replace("507228535", "507228536")
        self.assertEqual(validate(changed, NAMES)["grpcBodyBytes"], 507228536)
        for old, new in [("stream=123", "stream=124"), ("offset=989 ", "offset=990 "),
                         ("8379690", "8379691"), ("complete=false", "complete=true"),
                         ("542265870", "542265869"), ("507228535", "335544320"),
                         ("507228535", "542265870"), ("compressed=true", "compressed=false"),
                         ("[32000, 0, 32000]", "[]"), (TRACE, ""), (TRACE, TRACE+TRACE)]:
            with self.subTest(old=old[:20]), self.assertRaises(ValueError):
                validate(LOG.replace(old, new, 1), NAMES)

    def test_bad_logs(self):
        for label, text in {
            "missing child": LOG.replace(CHILD_LOG, "", 1),
            "wrong child": LOG.replace(CHILD, "fake", 1),
            "duplicate": LOG + PAGES,
            "missing": BLOCK,
            "missing ok": LOG.replace("\nok\n", "\n", 1),
            "cut": LOG[:-10],
            "ignored": LOG.replace("... transport", "... ignored"),
            "failed": LOG.replace("0 failed", "1 failed", 1),
            "page count": LOG.replace("pages=65", "pages=64"),
            "wrong bytes": LOG.replace("507228535", "0"),
            "duplicate counter": LOG + LOOPBACK + "\n",
            "dangling": LOG + "running 1 test\n",
            "stray": LOG + "ok\n",
            "declared count": LOG.replace("running 1 test", "running 2 tests", 1),
            "extra case": LOG + "running 1 test\ntest unplanned ... ok\n" + summary(1),
        }.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                validate(text, NAMES)

    def test_wallet_scope(self):
        for log in (WALLET.replace("0 filtered", "1 filtered"), WALLET.replace("test b", "test a"),
                    WALLET + "running 0 tests\n" + summary(0)):
            with self.assertRaises(ValueError):
                validate(log, ["a", "b"], wallet=True)

    def test_altered_manifest(self):
        with self.assertRaises(ValueError):
            verify(b'{"wallet":["a","b"]}', "wallet", WALLET.encode())


if __name__ == "__main__":
    unittest.main()
