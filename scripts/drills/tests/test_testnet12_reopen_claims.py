"""Synthetic read-only replies for reopening the same isolated archival copy."""
from hashlib import blake2b, sha256
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_reopen_claims import snapshot


def h(n):
    return bytes([n]).hex() * 64


def outpoint(i):
    return h(4) + ":" + str(i)


def sized(data):
    return len(data).to_bytes(8, "little") + data


class Reader:
    def __init__(self, count=1, budget=False, payouts=()):
        self.tip = dict(block=h(1), parent=h(2), daa=2120)
        self.change = lambda method, row: None
        self.batches = []
        self.rows = {
            "claims": [(bytes.fromhex(h(3)), b"old")],
            "bonds": [(bytes.fromhex(h(4)) + i.to_bytes(4, "little"), b"bond") for i in range(count)],
            "pending-payouts-v32": sorted(payouts),
        }

        def root(collection, label):
            rows = self.rows[collection]
            data = sized(label) + len(rows).to_bytes(8, "little") + b"".join(sized(k) + sized(v) for k, v in rows)
            return blake2b(data, key=b"misaka-palw/state-v2/collection/v1").digest()

        epoch = b"\1" + bytes(8) + b"\1\0\0\0" + bytes(72) if budget else b"\0"
        self.pre = (b"\x16\0" + root("bonds", b"bonds") + bytes(6 * 64) + epoch + bytes(2 * 64)
                    + root("claims", b"claims") + root("pending-payouts-v32", b"pending_payouts"))
        self.tip["palwCommitment"] = blake2b(self.pre, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()

    def call(self, method, params=None):
        row = self.reply(method, params)
        self.change(method, row)
        return row

    def reply(self, method, p):
        def view(kind, **fields):
            return dict(available=True, found=True, nowDaa=2121,
                        viewJson=json.dumps(dict(kind=kind, nowDaa=2121, **fields)))

        if method == "getBlockDagInfo":
            return dict(sink=h(1), virtualDaaScore=2120)
        if method == "getPalwStateProof":
            return dict(available=True, **p, header=dict(hash=h(1), palwStateRoot=self.tip["palwCommitment"]),
                        statePreimage=list(self.pre),
                        rows=[dict(key=list(k), value=list(v)) for k, v in self.rows[p["collection"]]])
        if method == "getPalwClaimDetail":
            return view("palwClaimDetail", tipBlock=h(1), tipDaa=2120, claim=dict(
                claimId=p["claimHex"], executorBond=outpoint(0), seats=[], classId=h(8),
                phase="final", securityCertification="not-certified"))
        if method == "getPalwCourtState":
            return view("palwCourtState", claimId=p["claimHex"], phase="final", claimHeld=True)
        if method == "getPalwFenceSchedule" and p["view"] == "claim-lifecycle":
            return view("palwClaimLifecycle", tipBlock=h(1), claimId=p["key"], route="chain", phase="final",
                        bond=outpoint(0), classId=h(8), certificationCode="not-certified", held=False)
        if method == "getPalwBondDetail":
            return view("palwBondDetail", bond=p["bond"], locks=dict(truncated=False),
                        claimsAsExecutor=dict(truncated=False), claimsAsSeat=dict(truncated=False))
        if method == "getPalwAcceptanceReads":
            self.batches.append(len(p["outpoints"]))
            return dict(available=True, sink=h(1), virtualDaa=2120,
                        reserveBalances=[dict(blockHash=b, known=True, balanceSompi=0) for b in p["reserveBlocks"]],
                        outpoints=[dict(outpoint=b, present=False) for b in p["outpoints"]])
        raise AssertionError(method)


class ReopenClaims(unittest.TestCase):
    def test_complete_read_is_not_certification_or_utxo_presence(self):
        rpc = Reader(65, budget=True)
        result = snapshot(rpc, rpc.tip, [h(3)])
        self.assertTrue(result["complete"])
        self.assertEqual(rpc.batches, [64, 1])
        self.assertEqual(result["claims"][h(3)]["lifecycle"]["certificationCode"], "not-certified")
        self.assertFalse(result["bonds"][outpoint(64)]["utxo"]["present"])
        self.assertEqual(json.loads(json.dumps(result)), snapshot(rpc, rpc.tip, [h(3)]))

    def test_missing_current_row_retains_parent_evidence_and_winner_contract(self):
        rpc = Reader()

        def missing(method, row):
            if method == "getPalwClaimDetail":
                row.update(found=False, viewJson="")
            if method == "getPalwFenceSchedule":
                row.update(available=False, found=False, nowDaa=0, viewJson="")
            if method == "getPalwCourtState":
                row["viewJson"] = json.dumps(dict(json.loads(row["viewJson"]), claimHeld=False, phase=None,
                                                  selectedBlock=h(1), winnerCourtContract=dict(originalBlock=h(9))))

        rpc.change = missing
        result = snapshot(rpc, rpc.tip, [h(3)])
        self.assertFalse(result["complete"])
        self.assertEqual(result["missing"][h(3) + "/detail"], "not-found-at-current-tip")
        self.assertEqual(result["missing"][h(3) + "/lifecycle"], "view-unavailable")
        self.assertTrue(result["parentCollections"]["claims"]["originalRowSha256"][h(3)])
        self.assertFalse(result["claims"][h(3)]["court"]["claimHeld"])

    def test_raw_and_vesting_queue_entries_are_independent(self):
        key = bytes.fromhex(h(3))
        digest = blake2b(key=b"misaka-palw/state-v2/vesting-payout/v1")
        digest.update(key)
        producer = bytearray(digest.digest())
        producer[0] = 0
        raw, vested = bytes(72), bytes([1]) * 72
        for has_raw, has_vested in ((True, False), (False, True), (True, True), (False, False)):
            entries = [(key, raw)] if has_raw else []
            if has_vested:
                entries.append((bytes(producer), vested))
            rpc = Reader(payouts=entries)
            result = snapshot(rpc, rpc.tip, [h(3)])
            self.assertTrue(result["complete"])
            queue = result["parentCollections"]["pending-payouts-v32"]
            self.assertEqual(queue["originalRowSha256"][h(3)], sha256(raw).hexdigest() if has_raw else None)
            self.assertEqual(queue["vestingProducer"][h(3)], dict(
                key=producer.hex(), rowSha256=sha256(vested).hexdigest() if has_vested else None))

    def test_confirmed_absence_rejects_current_chain_row_but_not_kernel_history(self):
        for remaining in ("court", "chain", "kernel"):
            rpc = Reader()

            def change(method, row):
                if method == "getPalwClaimDetail":
                    row.update(found=False, viewJson="")
                elif method == "getPalwCourtState" and remaining != "court":
                    row.update(found=False, viewJson="")
                elif method == "getPalwFenceSchedule":
                    if remaining == "court":
                        row.update(found=False, viewJson="")
                    elif remaining == "kernel":
                        row["viewJson"] = json.dumps(dict(kind="palwClaimLifecycle", route="kernel",
                                                         nowDaa=2121, claimId=h(3), tipBlock=h(1)))

            rpc.change = change
            with self.subTest(remaining=remaining):
                if remaining == "kernel":
                    result = snapshot(rpc, rpc.tip, [h(3)])
                    self.assertFalse(result["complete"])
                    self.assertEqual(result["claims"][h(3)]["lifecycle"]["route"], "kernel")
                else:
                    with self.assertRaisesRegex(ValueError, "current claim absent"):
                        snapshot(rpc, rpc.tip, [h(3)])

    def test_unavailable_is_not_confirmed_absence(self):
        rpc = Reader()

        def unavailable(method, row):
            if method == "getPalwClaimDetail":
                row.update(available=False, found=False, nowDaa=0, viewJson="")

        rpc.change = unavailable
        result = snapshot(rpc, rpc.tip, [h(3)])
        self.assertFalse(result["complete"])
        self.assertTrue(result["claims"][h(3)]["court"]["claimHeld"])
        self.assertEqual(result["missing"], {h(3) + "/detail": "view-unavailable"})

    def test_truncated_bond_and_unknown_zero(self):
        rpc = Reader()

        def partial(method, row):
            if method == "getPalwBondDetail":
                doc = json.loads(row["viewJson"])
                doc["locks"]["truncated"] = True
                row["viewJson"] = json.dumps(doc)
            if method == "getPalwAcceptanceReads":
                row["reserveBalances"][0]["known"] = False

        rpc.change = partial
        result = snapshot(rpc, rpc.tip, [h(3)])
        self.assertFalse(result["complete"])
        self.assertEqual(result["missing"], {outpoint(0): "bond-view-truncated", h(1): "reserve-unknown"})

    def test_reject_corrupted_collection_or_moved_read(self):
        for target, edit in (
            ("getPalwStateProof", lambda r: r["rows"][0].update(value=[0])),
            ("getPalwClaimDetail", lambda r: r.update(nowDaa=2120)),
            ("getPalwCourtState", lambda r: r.update(viewJson=json.dumps(dict(json.loads(r["viewJson"]), claimId=h(5))))),
            ("getPalwFenceSchedule", lambda r: r.update(viewJson=json.dumps(dict(json.loads(r["viewJson"]), tipBlock=h(6))))),
            ("getPalwAcceptanceReads", lambda r: r.update(sink=h(9))),
            ("getPalwAcceptanceReads", lambda r: r["outpoints"].append(r["outpoints"][0])),
        ):
            rpc = Reader()
            rpc.change = lambda method, row: edit(row) if method == target else None
            with self.subTest(target=target), self.assertRaises(ValueError):
                snapshot(rpc, rpc.tip, [h(3)])


if __name__ == "__main__":
    unittest.main()


class ExecutorInventory(unittest.TestCase):
    def fixture(self):
        class Live(Reader):
            def reply(self, method, p):
                if method == "getPalwClaims":
                    assert p["includeTerminal"] and p["role"] == "executor"
                    data = self.reply("getPalwClaimDetail", {"claimHex": h(3)})
                    row = json.loads(data["viewJson"])["claim"]
                    return dict(available=True, role=p["role"], bond=p["bond"], tipDaa=2120, truncated=False,
                                vestingOnlyTruncated=False, claims=[row], vestingOnlyRows=[])
                result = super().reply(method, p)
                if method in ("getPalwClaimDetail", "getPalwCourtState"):
                    doc = json.loads(result["viewJson"])
                    doc.update(accusationPending=False, daSessions=[], courtSessions=[], dispute=None)
                    if method == "getPalwClaimDetail":
                        doc["claim"].update(openCourts=0, phaseDaa=2100, acceptedDaa=1800,
                                            acceptedBlock=h(11), reservedSompi="9")
                    else:
                        doc["openCourts"] = 0
                    result["viewJson"] = json.dumps(doc)
                return result
        rpc = Live()
        return rpc, snapshot(rpc, rpc.tip, [h(3)])

    def test_unchanged_executor_and_one_sided_inventory(self):
        from testnet12_reopen_claims import compare_current
        rpc, report = self.fixture()
        output = compare_current(rpc, rpc.tip, report)
        self.assertEqual(output["originalInCurrent"], [h(3)])
        self.assertEqual(output["left"], [])
        self.assertEqual(output["entered"], [])
        report["parentCollections"]["claims"]["rowSha256"].clear()
        self.assertEqual(compare_current(rpc, rpc.tip, report)["entered"], [h(3)])

    def test_hidden_obligations_and_truncated_lists_are_not_complete(self):
        from testnet12_reopen_claims import compare_current
        for field in ("claim", "truncated", "vestingOnlyTruncated", "wrongPhase", "court"):
            rpc, report = self.fixture()

            def mutate(method, row):
                if method == "getPalwClaims":
                    if field == "claim":
                        row["claims"].clear()
                    elif field == "wrongPhase":
                        row["claims"][0]["phase"] = "voided"
                    elif field != "court":
                        row[field] = True
                if method == "getPalwCourtState" and field == "court":
                    row["viewJson"] = json.dumps(dict(json.loads(row["viewJson"]), openCourts=1))

            rpc.change = mutate
            with self.subTest(field=field), self.assertRaises((RuntimeError, ValueError)):
                compare_current(rpc, rpc.tip, report)
