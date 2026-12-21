"""Offline preparation tests. All records here are synthetic data."""
from contextlib import redirect_stdout
from copy import deepcopy
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from test_testnet12_pq_migration_inputs import fixture, digest
from test_testnet12_pq_recovery_inputs import filled
from test_testnet12_public_fence_preflight import snapshot
import testnet12_pq_prepare as prep


def setup_packet():
    origin = dict(checkpoint=snapshot(30039, 30039, "a" * 128)["checkpoint"],
                  liveRows=0, liveSompi="0", captureSha256="1" * 64)
    packet = prep.blank(origin)
    assets = fixture()
    packet.update(recovery=filled(), assets=assets, enrollmentEvidence="2" * 64, inventoryEvidence="3" * 64)
    dest = assets["migration"]
    owner = dest["registrations"][0]
    record = {key: owner[key] for key in ("owner", "recipient", "pqKey", "statement", "verificationReceipt")}
    record.update(network=packet["recovery"]["network"], genesis=origin["checkpoint"]["genesis"],
                  checkpoint=origin["checkpoint"]["block"], nonce=12, deadlineDaa=30100,
                  rights=[dest["rights"][0]["id"]])
    packet["ownerRecords"] = [record]
    return deepcopy(origin), packet


class PreparationTests(unittest.TestCase):
    def test_separate_preparation_never_substitutes_for_joint_check(self):
        origin, packet = setup_packet()
        roster = prep.blank(origin)
        roster.update(recovery=packet["recovery"], enrollmentEvidence=packet["enrollmentEvidence"])
        self.assertFalse(prep.enrollment_inputs(origin, roster)["authorization_verified"])
        assets = prep.blank(origin)
        assets.update(assets=packet["assets"], ownerRecords=packet["ownerRecords"], inventoryEvidence=packet["inventoryEvidence"])
        self.assertEqual(prep.migration_inputs(origin, assets)["frozenRights"], 1)
        for partial in (roster, assets):
            with self.assertRaises(ValueError):
                prep.review(origin, partial)
        assets["recovery"]["network"] = assets["ownerRecords"][0]["network"] = digest(53)
        with self.assertRaisesRegex(ValueError, "migration domain"):
            prep.migration_inputs(origin, assets)
        with self.assertRaisesRegex(ValueError, "enrollment evidence"):
            prep.enrollment_inputs(origin, dict(roster, enrollmentEvidence=None))

    def test_unsigned_projection_only(self):
        origin, packet = setup_packet()
        result = prep.review(origin, packet)
        self.assertEqual(result["scope"], "offline_consistency_only")
        self.assertFalse(result["recovery"]["authorization_verified"])
        self.assertEqual(result["assets"]["preservedObligations"], 1)
        self.assertEqual(result["assets"]["frozenRights"], 1)
        with self.assertRaises(ValueError):
            prep.review(origin, prep.blank(origin))

    def test_wrong_origin_missing_evidence_and_no_authority(self):
        origin, packet = setup_packet()
        for edit in (lambda p: p["source"].update(captureSha256="b" * 64),
                     lambda p: p.update(enrollmentEvidence=None),
                     lambda p: p.update(inventoryEvidence=p["enrollmentEvidence"]),
                     lambda p: p.update(ownerRecords=[]),
                     lambda p: p.update(privateKey="not valid")):
            bad = deepcopy(packet)
            edit(bad)
            with self.assertRaises(ValueError):
                prep.review(origin, bad)

    def test_approval_bound_to_registration_and_checkpoint(self):
        origin, packet = setup_packet()
        for field, value in (("nonce", True), ("deadlineDaa", 30039), ("network", "d" * 128),
                             ("checkpoint", "f" * 128), ("pqKey", "1" * 128),
                             ("rights", [digest(2)]), ("rights", [digest(1), digest(1)])):
            bad = deepcopy(packet)
            bad["ownerRecords"][0][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                prep.review(origin, bad)
        packet["ownerRecords"].append(dict(packet["ownerRecords"][0], nonce=3))
        with self.assertRaisesRegex(ValueError, "reused owner statement"):
            prep.review(origin, packet)

    def test_one_to_one_registration(self):
        origin, packet = setup_packet()
        dest = packet["assets"]["migration"]
        dest["rights"][1].update(disposition="migrate", recipient=digest(23))
        first = dest["registrations"][0]
        other = dict(owner=digest(8), recipient=digest(23), pqKey=digest(24), statement=digest(25),
                     legacySignature=digest(26, 64), pqPossessionSignature=digest(27, 64),
                     verificationReceipt=digest(28, 64))
        dest["registrations"].append(other)
        self.assertEqual(prep.migration.check(packet["assets"])["matchedRegistrations"], 2)
        for key in ("pqKey", "statement", "legacySignature", "pqPossessionSignature", "verificationReceipt"):
            saved = other[key]
            other[key] = first[key]
            with self.subTest(field=key), self.assertRaisesRegex(ValueError, "ambiguous"):
                prep.migration.check(packet["assets"])
            other[key] = saved

    def test_missing_field_report_does_not_echo_submitted_values(self):
        origin, packet = setup_packet()
        self.assertEqual(prep.gaps(origin, packet)["missingFields"], [])
        pending = prep.blank(origin)
        result = prep.gaps(origin, pending)
        for name in ("recovery.seats[0].operator", "recovery.plan.commitment",
                     "assets.inventory.coverage.nativeUtxo", "enrollmentEvidence"):
            self.assertIn(name, result["missingFields"])
        pending["recovery"]["seats"][0]["privateKey"] = "not valid"
        with self.assertRaisesRegex(ValueError, "unexpected submission shape"):
            prep.gaps(origin, pending)

    def test_gaps_visits_submitted_rows_even_when_template_has_no_row(self):
        origin, packet = setup_packet()
        packet["assets"]["inventory"]["rights"][0]["terms"] = None
        packet["assets"]["migration"]["obligations"][0]["dueDaa"] = None
        packet["assets"]["migration"]["registrations"][0]["pqKey"] = None
        packet["ownerRecords"][0]["rights"] = None
        result = prep.gaps(origin, packet)
        self.assertCountEqual(result["missingFields"], [
            "assets.inventory.rights[0].terms",
            "assets.migration.obligations[0].dueDaa",
            "assets.migration.registrations[0].pqKey",
            "ownerRecords[0].rights",
        ])
        self.assertEqual(prep.safe_reason(FileNotFoundError(2, "missing", "sensitive-file-name")),
                         "required evidence file missing")
        packet["assets"]["inventory"]["rights"][0]["unknown"] = "sensitive-example"
        with self.assertRaisesRegex(ValueError, "unexpected submission shape"):
            prep.gaps(origin, packet)

    def test_market_audit_is_for_the_parent_only(self):
        origin, _ = setup_packet()
        cp = origin["checkpoint"]
        report = dict(version=1, selectedBlock=cp["parent"], palwRoot=cp["parentStateRoot"], daa=30038,
                      models=[dict(line=digest(1), convertedAmounts=dict(
                          holderAtoms="200000000", inventoryAtoms="1", issuedAtoms="200000004",
                          retiredAtoms="3", realSompi="10", virtualSompi="0", lockedSeedSompi="10"))],
                      legacyHoldings=[dict(line=digest(1), legacyOwner=digest(2), whole="2", atoms="200000000")],
                      retainedClaims=[], queuedNativePayouts=[dict(key=digest(8), payee=digest(9), sompi="11")])
        result = prep.market_summary(origin, report)
        self.assertEqual(result["queuedSompi"], "11")
        self.assertFalse(result["marketSettlementVerified"])
        for edit in (lambda p: p.update(selectedBlock=cp["block"]), lambda p: p.update(palwRoot=digest(4)),
                     lambda p: p["models"][0]["convertedAmounts"].update(retiredAtoms="4"),
                     lambda p: p["models"][0]["convertedAmounts"].update(realSompi="9"),
                     lambda p: p["legacyHoldings"].clear(), lambda p: p["legacyHoldings"][0].update(whole="3"),
                     lambda p: p["legacyHoldings"].append(p["legacyHoldings"][0]),
                     lambda p: p["queuedNativePayouts"].append(p["queuedNativePayouts"][0]),
                     lambda p: p["queuedNativePayouts"][0].update(payee=None)):
            bad = deepcopy(report)
            edit(bad)
            with self.assertRaises(ValueError):
                prep.market_summary(origin, bad)

    def test_post_inventory_requires_child_and_unchanged_four_peers_at_same_daa(self):
        origin, _ = setup_packet()
        parent = snapshot(30039, 30039, "a" * 128)
        child = snapshot(30039, 30039, "f" * 128)
        child["checkpoint"].update(parent=origin["checkpoint"]["block"], blue=30140)
        origin["vestingRoot"] = child["checkpoint"]["parentStateRoot"]
        raw = b"post-state"
        proof = dict(captureSha256=origin["captureSha256"], parent=parent, before=child, after=deepcopy(child),
                     carriage=dict(parent="a" * 128, root=origin["vestingRoot"], bytes=len(raw),
                                   sha256=sha256(raw).hexdigest()))
        report = dict(version=1, selectedBlock="a" * 128, palwRoot=origin["vestingRoot"], daa=30039,
                      models=[dict(line=digest(1), convertedAmounts=dict(
                          holderAtoms="200000000", inventoryAtoms="1", issuedAtoms="200000004",
                          retiredAtoms="3", realSompi="10", virtualSompi="0", lockedSeedSompi="10"))],
                      legacyHoldings=[dict(line=digest(1), legacyOwner=digest(2), whole="2", atoms="200000000")],
                      retainedClaims=[], queuedNativePayouts=[])
        with TemporaryDirectory() as tmp:
            directory = Path(tmp)
            (directory / "post-market.json").write_text(json.dumps(report))
            (directory / "post.json").write_text(json.dumps(proof))
            (directory / "post.borsh").write_bytes(raw)
            origin2 = prep.attach_post_inventory(origin, directory)
            form = prep.blank(origin2)
            self.assertEqual(form["format"], "t12-offline-inventory-2")
            report["models"][0]["moe3AlreadyExists"] = False
            report["legacyHoldings"][0]["holdingSinceDaa"] = 2600
            market = directory / "post-market.json"
            market.write_text(json.dumps(report))
            observed = prep.attach_post_inventory(origin, directory)
            result = prep.ledger_preparation(observed, directory)
            self.assertFalse(result["manualSubmissionRequired"])
            self.assertFalse(result["inventoryComplete"])
            self.assertFalse(result["component"]["activationAllowed"])
            self.assertFalse(result["componentReceiptMatched"])
            self.assertIsNone(result["nativeVestingReview"])
            self.assertEqual(result["positions"][0]["recipient"], digest(2))
            self.assertEqual(result["positions"][0]["disposition"], "freeze")
            receipt = directory / "post-frozen-positions.json"
            receipt.write_text(json.dumps(result["component"]))
            self.assertTrue(prep.ledger_preparation(observed, directory)["componentReceiptMatched"])
            receipt.write_text(json.dumps(dict(result["component"], blue=1)))
            with self.assertRaisesRegex(ValueError, "component mismatch"):
                prep.ledger_preparation(observed, directory)
            report["legacyHoldings"][0]["holdingSinceDaa"] = 30040
            market.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "changed market export"):
                prep.ledger_preparation(observed, directory)
            with self.assertRaisesRegex(ValueError, "tenure"):
                prep.ledger_preparation(prep.attach_post_inventory(origin, directory), directory)
            right = form["assets"]["inventory"]["rights"][0]
            self.assertEqual(right["owner"], digest(2))
            self.assertEqual(right["quantity"], "200000000")
            self.assertIn("assets.inventory.rights[0].terms", prep.gaps(origin2, form)["missingFields"])
            for rights in ([], [right, right], [dict(right, quantity="2")], [dict(right, owner=digest(7))],
                           [right, dict(right, owner=digest(7))]):
                with self.assertRaises(ValueError):
                    prep.check_positions(origin2, rights)
            for change in (lambda d: d["before"]["nodes"][0].update(importEpoch=2),
                           lambda d: d["parent"]["nodes"][1].update(peer="0"),
                           lambda d: d["after"]["checkpoint"].update(parent=digest(7)),
                           lambda d: d.update(captureSha256="e" * 64),
                           lambda d: d["carriage"].update(root=digest(9))):
                bad = deepcopy(proof)
                change(bad)
                (directory / "post.json").write_text(json.dumps(bad))
                with self.assertRaises(ValueError):
                    prep.attach_post_inventory(origin, directory)
            (directory / "post.json").write_text(json.dumps(proof))
            (directory / "post.borsh").write_bytes(raw + b"x")
            with self.assertRaisesRegex(ValueError, "post-state export mismatch"):
                prep.attach_post_inventory(origin, directory)

    def test_native_scope_measures_only_the_pinned_parent_and_never_authorizes(self):
        origin, _ = setup_packet()
        origin.update(postInventory={"child": digest(77)}, vestingRoot=digest(78))
        pin = prep.archive_pin(origin)
        report = {k: pin[k] for k in ("genesis", "params", "schedule", "block", "daa", "blue",
                                     "vestingStateRoot", "utxoCommitment")}
        report.update(scope="precut_native_utxo_measurement_only", activationAllowed=False, nativeCount=2,
                      nativeSompi=str(2**64 + 1), otherCount=1, otherSompi="7")
        result = prep.native_scope_result(origin, report)
        self.assertEqual(result["nativeSompi"], str(2**64 + 1))
        self.assertFalse(result["rightsVerified"] or result["migrationChecked"])
        with self.assertRaises(ValueError):
            prep.archive_result(origin, report)
        for change in (dict(block=digest(77)), dict(vestingStateRoot=digest(80)), dict(utxoCommitment=digest(81)),
                       dict(blue=float(pin["blue"])), dict(scope="verified"), dict(activationAllowed=0),
                       dict(nativeCount=True), dict(otherCount=0), dict(nativeSompi="01"), dict(otherSompi=7),
                       dict(otherSompi=str(2**64)), dict(nativeCount=2**64), dict(migration="approved")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                prep.native_scope_result(origin, dict(report, **change))

    def test_native_scope_cli_binds_child_evidence_and_rejects_duplicate_json_fields(self):
        origin, _ = setup_packet()
        origin.update(postInventory={"child": digest(77), "captureSha256": "a" * 64, "exportSha256": "b" * 64},
                      vestingRoot=digest(78))
        pin = prep.archive_pin(origin)
        report = {k: pin[k] for k in ("genesis", "params", "schedule", "block", "daa", "blue",
                                     "vestingStateRoot", "utxoCommitment")}
        report.update(scope="precut_native_utxo_measurement_only", activationAllowed=False, nativeCount=0,
                      nativeSompi="0", otherCount=0, otherSompi="0")
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "measurement.json"
            argv = ["prepare", "--directory", tmp, "--post-directory", tmp, "--native-scope-report", str(path)]
            for duplicate in (False, True):
                raw = json.dumps(report)
                if duplicate:
                    raw = '{"nativeCount":0,' + raw[1:]
                path.write_text(raw)
                output = StringIO()
                with patch.object(prep.sys, "argv", argv), patch.object(prep, "source", return_value=origin), \
                        patch.object(prep, "attach_post_inventory", return_value=origin), redirect_stdout(output):
                    code = prep.main()
                result = json.loads(output.getvalue())
                self.assertFalse(result["activationAllowed"] or result["independentInventoryCompared"])
                self.assertEqual(code, 2 if duplicate else 0)
                if not duplicate:
                    self.assertEqual(result["child"], digest(77))
                    self.assertEqual(result["nativeScopeSha256"], sha256(raw.encode()).hexdigest())

    def test_archival_record_cannot_promote_a_different_tip_or_authorize_a_cut(self):
        origin, _ = setup_packet()
        with self.assertRaisesRegex(ValueError, "child evidence"):
            prep.archive_pin(origin)
        origin.update(postInventory={"child": digest(77)}, vestingRoot=digest(78))
        pin = prep.archive_pin(origin)
        self.assertEqual(pin["block"], origin["checkpoint"]["block"])
        report = {k: pin[k] for k in ("genesis", "params", "schedule", "block", "daa", "blue", "vestingStateRoot")}
        report.update(scope="recorded_market_liabilities_only", activationAllowed=False, reconciliation=digest(79),
                      openOrders=0, unpaidRefunds=0, unpaidSales=0, unsettledLegs=0)
        self.assertFalse(prep.archive_result(origin, report)["marketSettlementVerified"])
        for change in (dict(block=digest(77)), dict(blue=pin["blue"]+1), dict(vestingStateRoot=digest(80)),
                       dict(scope="verified"), dict(activationAllowed=True), dict(openOrders=False),
                       dict(unpaidRefunds=1), dict(unpaidSales=1), dict(unsettledLegs=1), dict(reconciliation="0"*128)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                prep.archive_result(origin, dict(report, **change))

    def test_independent_inventory_and_old_market_history_match_at_one_pin(self):
        origin, packet = setup_packet()
        debt = packet["assets"]["inventory"]["obligations"][0]
        origin.update(vestingRoot=digest(78), postInventory=dict(
            child=digest(77), legacyLines=[], holdings=[],
            queuedNativePayouts=[dict(key=digest(62), payee=digest(63), sompi=debt["quantity"])]))
        packet.update(source=deepcopy(origin), format="t12-offline-inventory-2")
        pin = prep.archive_pin(origin)
        counters = dict.fromkeys(prep.migration.MARKET_COUNTS, 0)
        archive = {k: pin[k] for k in ("genesis", "params", "schedule", "block", "daa", "blue", "vestingStateRoot")}
        archive.update(scope="recorded_market_liabilities_only", activationAllowed=False, reconciliation=digest(79),
                       **{k: counters[k] for k in ("openOrders", "unpaidRefunds", "unpaidSales", "unsettledLegs")})
        market = dict(pin=pin, archiveReportSha256=digest(80, 64), acceptedHistorySha256=digest(81, 64),
                      settlementHistorySha256=digest(82, 64), **counters)
        supplied = packet["assets"]["inventory"]
        independent = dict(pin=pin, rewardLinks=[], inventory=deepcopy({
            k: supplied[k] for k in ("coverage", "rights", "obligations")}),
            payoutLinks=[dict(key=digest(62), obligationId=debt["id"], payee=digest(63),
                              beneficiary=debt["beneficiary"], verificationReceipt=digest(83, 64))])

        def compare(item=independent, history=market, archive_report=archive, submission=packet):
            prep.migration_inputs(origin, submission)
            return prep.compare_migration_exports(
                origin, submission, (item, packet["inventoryEvidence"]), (archive_report, digest(80, 64)),
                (history, supplied["market"]["reconciliation"]))

        compared = compare()
        self.assertEqual(compared["nativePayoutObligationsCompared"], 1)
        self.assertTrue(compared["independentMarketHistoryCompared"])
        self.assertFalse(compared["marketSettlementVerified"])
        for fields in (dict(pin=dict(pin, block=digest(61))), dict(archiveReportSha256=digest(61, 64)),
                       dict(acceptedHistorySha256=market["settlementHistorySha256"]), dict(nextChildSettlements=1),
                       dict(deferredRefunds=None), dict(unpaidFees=False)):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                compare(history=dict(market, **fields))
        for changes in (dict(payoutLinks=[]),
                        dict(payoutLinks=[dict(independent["payoutLinks"][0], payee=digest(60))]),
                        dict(rewardLinks=[dict(claim=digest(61))])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                compare(item=dict(independent, **changes))
        for collection in ("rights", "obligations"):
            omitted = deepcopy(packet)
            for side in ("inventory", "migration"):
                omitted["assets"][side][collection].pop()
            with self.subTest(collection=collection), self.assertRaisesRegex(ValueError, "differ from independent export"):
                compare(submission=omitted)

        with TemporaryDirectory() as tmp:
            path = Path(tmp)

            def save(name, value):
                data = json.dumps(value).encode()
                (path / name).write_bytes(data)
                return sha256(data).hexdigest()

            def cli(*args):
                output = StringIO()
                argv = ["prepare", "--directory", tmp, "--post-directory", tmp, *map(str, args)]
                with patch.object(prep.sys, "argv", argv), patch.object(prep, "source", return_value=origin), \
                        patch.object(prep, "attach_post_inventory", return_value=origin), redirect_stdout(output):
                    code = prep.main()
                return code, json.loads(output.getvalue())

            packet["inventoryEvidence"] = save("inventory.json", independent)
            market["archiveReportSha256"] = save("archive.json", archive)
            manifest_sha = save("market.json", market)
            for side in ("inventory", "migration"):
                packet["assets"][side]["market"]["reconciliation"] = manifest_sha
            packet_path = path / "packet.json"
            files = ("--independent-inventory", path / "inventory.json", "--recorded-market-history",
                     path / "archive.json", "--independent-market-history", path / "market.json",
                     "--independent-enrollment", path / "enrollment.json", "--independent-digests", path / "digests.json")
            code, templates = cli("--independent-templates")
            self.assertEqual(code, 0)
            self.assertIsNone(templates["market"]["unpaidFees"])
            self.assertIsNone(templates["inventory"]["payoutLinks"][0]["obligationId"])
            self.assertIsNone(templates["enrollment"]["authority"])
            self.assertIsNone(templates["digests"]["enrollmentSha256"])
            audit = dict(templates["enrollment"], authority="t12_activation_manifest", authority_reference=digest(84),
                         enrollment={field: packet["recovery"][field] for field in prep.recovery.ENROLLMENT_FIELDS})

            def pin_audit(audited):
                packet["enrollmentEvidence"] = save("enrollment.json", audited)
                save("packet.json", packet)
                return save("digests.json", dict(inventorySha256=packet["inventoryEvidence"],
                                                archiveSha256=market["archiveReportSha256"], marketSha256=manifest_sha,
                                                enrollmentSha256=packet["enrollmentEvidence"]))

            pin_sha = pin_audit(audit)
            code, incomplete = cli("--check-independent", packet_path)
            self.assertEqual(code, 2)
            self.assertFalse(incomplete["independentMarketHistoryCompared"])
            code, legacy = cli("--check", packet_path)
            self.assertEqual(code, 0)
            self.assertFalse(legacy["independentMarketHistoryCompared"])
            code, combined = cli("--check-independent", packet_path, *files, "--independent-digests-sha256", pin_sha)
            self.assertEqual(code, 0)
            self.assertTrue(combined["independentMarketHistoryCompared"])
            self.assertTrue(combined["independentEnrollmentCompared"])
            self.assertFalse(combined["recovery"]["authorization_verified"])
            self.assertFalse(combined["activationAllowed"])
            self.assertFalse(combined["signaturesVerified"])
            inventory_audit = combined["parentInventoryAudit"]
            self.assertFalse(inventory_audit["parentInventoryReady"])
            self.assertEqual(inventory_audit["selectedPointValues"], {
                "anchor": {"block": pin["block"], "daa_score": pin["daa"], "blue_score": pin["blue"],
                           "palw_state": pin["vestingStateRoot"]},
                "utxo_commitment": pin["utxoCommitment"],
            })
            self.assertEqual(inventory_audit["enrollmentProjectionValues"]["emergency_plan"],
                             packet["recovery"]["plan"]["commitment"])
            self.assertEqual(inventory_audit["evidenceSha256"]["inventorySha256"], packet["inventoryEvidence"])
            self.assertEqual(inventory_audit["evidenceSha256"]["manifestSha256"], pin_sha)
            self.assertEqual(inventory_audit["marketArchiveProjection"]["reconciliation"], archive["reconciliation"])
            self.assertIn("market_close", inventory_audit["missingParentInventoryFields"])
            self.assertIn("evm_commitment", inventory_audit["missingParentInventoryFields"])
            self.assertNotIn("parentInventoryAudit", legacy)
            self.assertNotIn(packet["recovery"]["seats"][0]["slh_public_key"], json.dumps(inventory_audit))
            for field, wrong in (("selected_parent", origin["checkpoint"]["parent"]),
                                 ("selected_state", origin["checkpoint"]["parentStateRoot"])):
                pin_sha = pin_audit(dict(audit, **{field: wrong}))
                code, rejected = cli("--check-independent", packet_path, *files, "--independent-digests-sha256", pin_sha)
                with self.subTest(field=field):
                    self.assertEqual(code, 2)
                    self.assertIn(field, rejected["reason"])
                    self.assertFalse(rejected["independentEnrollmentCompared"])
                    self.assertFalse(rejected["independentMarketHistoryCompared"])
                    self.assertNotIn("parentInventoryAudit", rejected)
            pin_sha = pin_audit(audit)
            code, rejected = cli("--check-independent", packet_path, *files, "--independent-digests-sha256", digest(85, 64))
            self.assertEqual(code, 2)
            self.assertIn("manifest mismatch", rejected["reason"])
            (path / "market.json").write_text('{"privateKey":"example-secret","privateKey":null}')
            code, rejected = cli("--check-independent", packet_path, *files, "--independent-digests-sha256", pin_sha)
            self.assertEqual(code, 2)
            self.assertFalse(rejected["independentMarketHistoryCompared"])
            self.assertNotIn("example-secret", json.dumps(rejected))
            self.assertNotIn("privateKey", json.dumps(rejected))

    def test_omission_on_both_sides_of_migration_does_not_pass(self):
        origin, packet = setup_packet()
        origin["postInventory"] = dict(legacyLines=[digest(10)], holdings=[
            dict(owner=digest(8), asset=digest(10), quantity="200000000")])
        packet.update(source=deepcopy(origin), format="t12-offline-inventory-2")
        with self.assertRaisesRegex(ValueError, "POSITION"):
            prep.review(origin, packet)
        for side in ("inventory", "migration"):
            packet["assets"][side]["rights"][1].update(kind="position", asset=digest(10), quantity="200000000")
        self.assertEqual(prep.review(origin, packet)["assets"]["frozenRights"], 1)

    def test_native_reward_rows_and_totals(self):
        origin, packet = setup_packet()
        for k in ("migration", "inventory"):
            packet["assets"][k]["rights"][1]["kind"] = "reward"
        for count, amount in ((0, "200"), (1, "199"), (1, "200")):
            origin.update(liveRows=count, liveSompi=amount)
            packet["source"] = deepcopy(origin)
            with self.assertRaisesRegex(ValueError, "live native rewards differ"):
                prep.review(origin, packet)

    def test_replay_required_only_for_independent_review_of_nonempty_vesting(self):
        origin, _ = setup_packet()
        self.assertFalse(prep.check_vesting_replay(origin, None, independent=True))
        with self.assertRaises(ValueError):
            prep.check_vesting_replay(origin, "ab"*32)
        origin["liveRows"] = 2
        self.assertFalse(prep.check_vesting_replay(origin, None))
        with self.assertRaisesRegex(ValueError, "missing native vesting replay"):
            prep.check_vesting_replay(origin, None, independent=True)

    def test_verified_native_legs_exclude_reserve_and_preserve_zero_rows(self):
        origin, packet = setup_packet()
        origin.update(vestingRoot=digest(31), liveRows=2, liveSompi="202")
        producer = dict(kind="producer", sompi="200", bond=digest(36) + ":1", payout=digest(33),
                        queueKey=prep.vesting_queue_key("producer", digest(32), digest(33)))
        reserve = dict(kind="reserve", sompi="2", bond=None, payout=None, queueKey=None)
        row = {"class": digest(30), "claim": digest(32), "expiryDaa": 29999, "finalDaa": 23000,
               "maturedAt": None, "sompi": "202", "legs": [producer, reserve]}
        zero = dict(row, claim=digest(35), expiryDaa=30000, sompi="0",
                    legs=[dict(producer, sompi="0", queueKey=prep.vesting_queue_key("producer", digest(35), digest(33))),
                          dict(reserve, sompi="0")])
        report = dict(version=1, selectedBlock=origin["checkpoint"]["block"], daa=origin["checkpoint"]["daa"],
                      palwRoot=origin["vestingRoot"], liveSompi="202", nativeVesting=[row, zero])
        with TemporaryDirectory() as tmp:
            def attach(data):
                (Path(tmp) / "post-vesting.json").write_text(json.dumps(data))
                return prep.attach_vesting(origin, Path(tmp))

            full = attach(report)
            pin = sha256(json.dumps(report).encode()).hexdigest()
            self.assertTrue(prep.check_vesting_replay(full, pin, independent=True))
            for fields in (dict(payout=digest(74)), dict(bond=digest(76)+":1")):
                changed = dict(row, legs=[dict(producer, **fields), reserve])
                altered = attach(dict(report, nativeVesting=[changed, zero]))
                with self.assertRaisesRegex(ValueError, "replay mismatch"):
                    prep.check_vesting_replay(altered, pin, independent=True)
            self.assertEqual(full["nativeVesting"]["zeroRows"], 1)
            self.assertEqual(full["nativeVesting"]["reserveSompi"], "2")
            self.assertEqual(len(full["nativeVesting"]["payees"]), 1)
            for wrong in (dict(report, selectedBlock=digest(1)), dict(report, palwRoot=digest(2)),
                          dict(report, nativeVesting=[row, row]), dict(report, nativeVesting=[row]),
                          dict(report, nativeVesting=[dict(row, legs=[producer, dict(reserve, bond=producer["bond"])]), zero]),
                          dict(report, nativeVesting=[dict(row, legs=[producer, dict(reserve, sompi="3")]), zero])):
                with self.assertRaises(ValueError):
                    attach(wrong)
            for bad in [dict(row, expiryDaa=22999), dict(row, maturedAt=30040), dict(row, maturedAt=22999),
                        dict(row, legs=[dict(producer, queueKey=digest(34)), reserve]),
                        dict(row, legs=[dict(producer, bond=digest(36) + ":4294967296"), reserve])]:
                with self.assertRaises(ValueError):
                    attach(dict(report, nativeVesting=[bad, zero]))
            seat = dict(producer, kind="seat", sompi="100", queueKey=prep.vesting_queue_key("seat", digest(32), digest(33)))
            seats = dict(row, legs=[dict(producer, sompi="0"), seat, seat, reserve])
            split = attach(dict(report, nativeVesting=[seats, zero]))
            self.assertEqual([item["legIndex"] for item in split["nativeVesting"]["payees"]], [1, 2])
            summary = prep.vesting_summary(split)
            self.assertEqual((summary["producerSompi"], summary["seatSompi"], summary["reserveSompi"]), ("0", "200", "2"))
            self.assertEqual((summary["positivePayeeLegs"], summary["distinctPositiveQueueKeys"]), (2, 1))
            self.assertFalse(summary["settlementVerified"] or summary["ownershipVerified"])
            with self.assertRaisesRegex(ValueError, "queue key"):
                attach(dict(report, nativeVesting=[dict(seats, legs=[*seats["legs"][:2], dict(seat, payout=digest(75)), reserve]), zero]))
            with self.assertRaisesRegex(ValueError, "queue key"):
                attach(dict(report, nativeVesting=[row, dict(zero, legs=[dict(producer, sompi="0"), zero["legs"][1]])]))
        form = prep.blank(full)
        self.assertEqual(form["format"], "t12-offline-inventory-3")
        self.assertEqual(prep.gaps(full, form)["expectedNativeRewards"], 1)
        for k in ("migration", "inventory"):
            packet["assets"][k]["rights"][1]["kind"] = "reward"
        right = packet["assets"]["inventory"]["rights"][1]
        packet.update(source=full, format=form["format"], rewardLinks=form["rewardLinks"])
        link = packet["rewardLinks"][0]
        link.update(owner=right["owner"], rightId=right["id"], verificationReceipt=digest(40, 64))
        prep.review(full, packet)
        for change in (dict(owner=digest(41)), dict(legIndex=1), dict(legIndex=False), dict(claim=digest(35)),
                       dict(rightId=digest(50)), dict(verificationReceipt=None)):
            with self.assertRaises(ValueError):
                prep.review(full, dict(packet, rewardLinks=[dict(link, **change)]))
        for k in ("migration", "inventory"):
            packet["assets"][k]["rights"][1]["quantity"] = "202"
        with self.assertRaisesRegex(ValueError, "beneficiary or amount"):
            prep.review(full, packet)

    def test_capture_accounting_and_parent_are_distinct(self):
        before = snapshot(30039, 30039, "a" * 128)
        data = b"parent"
        cp = before["checkpoint"]
        amounts = dict(createdSompi="6", movedSompi="2", burnedSompi="1", liveSompi="3")
        record = dict(before=before, after=deepcopy(before), diagnosticOnly=True,
                      parentCarriage=dict(parent=cp["parent"], root=cp["parentStateRoot"],
                                          bytes=len(data), sha256=sha256(data).hexdigest()),
                      tipAccounting=dict(vestingStateRoot="d" * 128, amounts=amounts, counts=dict(liveRows=1, tipDaa=30039)),
                      parentObligations=dict(courtRowsSha256="1" * 64))
        with TemporaryDirectory() as tmp:
            path = Path(tmp)
            export = path / "capture.json"
            parent = path / "parent.borsh"
            parent.write_bytes(data)
            export.write_text(json.dumps(record))
            self.assertEqual(prep.source(path)["liveSompi"], "3")
            for edit in (lambda p: p["after"]["nodes"][0].update(importEpoch=1),
                         lambda p: p["parentCarriage"].update(parent=cp["block"]),
                         lambda p: p["tipAccounting"]["counts"].update(liveRows=True),
                         lambda p: p["tipAccounting"]["amounts"].update(liveSompi="03"),
                         lambda p: p["tipAccounting"]["amounts"].update(movedSompi="3")):
                bad = deepcopy(record)
                edit(bad)
                export.write_text(json.dumps(bad))
                with self.assertRaises(ValueError):
                    prep.source(path)
            export.write_text(json.dumps(record))
            parent.write_bytes(data + b"x")
            with self.assertRaisesRegex(ValueError, "parent export mismatch"):
                prep.source(path)
            export.write_text('{"k": 1, "k": 1}')
            with self.assertRaisesRegex(ValueError, "duplicate_json_key"):
                prep.load(export)


if __name__ == "__main__":
    unittest.main()
