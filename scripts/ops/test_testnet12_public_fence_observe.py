"""Exercise the four-peer diagnostic without opening a real socket."""
import json
import os
from copy import deepcopy
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import testnet12_public_fence_observe as probe
import testnet12_mad2_funding as funding
import smol_admission_carriers as smol
from assemble_testnet12_paid_profile import assemble
from test_testnet12_public_fence_preflight import snapshot


OLD, NEW, AMOUNT = "a" * 128, "e" * 128, 20_165_333_013


class Peer:
    def __init__(self, cohort, index):
        self.cohort = cohort
        self.index = index
        self.keys = []
        self.admissions = []

    def call(self, method, args=None):
        if method == "getBlockDagInfo":
            self.cohort.reads += 1
            self.cohort.tip = OLD if self.cohort.reads == 1 else NEW
            return {"sink": self.cohort.tip}
        if method == "getPalwBondDetail":
            i = funding.service_points(probe.gate.OLD_CUT).index(args["bond"])
            row = dict(version=1, kind="palwBondDetail", bond=args["bond"], nowDaa=30640,
                       operatorId=str(i+1)*128, status="active", registeredDaa=0, collateralSompi=AMOUNT)
            if i == 0:
                row.update(self.cohort.detail)
            return dict(available=True, found=True, nowDaa=30640, viewJson=json.dumps(row))
        if method == "getPalwProducerFacts":
            assert args["withBond"] and args["classId"] == smol.CLASS
            assert f'{args["bondTransactionId"]}:{args["bondIndex"]}' == smol.REGISTRANT_BOND
            facts = dict(available=True, chainPoint=self.cohort.tip, daaScore=30639, classId=smol.CLASS,
                         bondKnown=True, bondRegisteredPubkey="ab"*2592, lockedBondOutpoints=[smol.REGISTRANT_BOND])
            facts.update(self.cohort.binding_facts)
            return facts
        if method == "getPalwAcceptanceReads":
            if args["outpoints"] == list(smol.ROOTS):
                coins = [dict(outpoint=k, present=True, amount=v, scriptHex=smol.SCRIPT[4:],
                              scriptVersion=0, blockDaaScore=29849, isCoinbase=False) for k, v in smol.ROOTS.items()]
                coins[0].update(self.cohort.binding_coin)
                return dict(available=True, sink=self.cohort.tip, virtualDaa=30639, reserveBalances=[], outpoints=coins)
            coins = [dict(outpoint=point, present=True, amount=AMOUNT) for point in args["outpoints"]]
            coins[-1].update(amount=funding.CONSENT_INPUT_SOMPI, scriptVersion=0, scriptHex=funding.SCRIPT[4:],
                             blockDaaScore=19852, isCoinbase=True)
            return dict(available=True, sink=self.cohort.tip, virtualDaa=30639, reserveBalances=[], outpoints=coins)
        assert method == "getPalwFenceSchedule"
        tip = self.cohort.tip
        if args["view"] == "tb1-committee":
            value = dict(network="testnet-12", commonRolesActivationDaa=24618, nowDaa=30639,
                         selectedTip=tip, selectedTipBlueScore=30739, initialRecovery={"state": "absent"},
                         timingInput="verified_plan", bootstrapPreparation=None)
        elif args["view"] == "mad2-admission":
            value = dict(kind="palwMad2Admission", selectedBlock=tip, selectedDaa=30639, nowDaa=30640,
                         authorityEnrolled=False, authority=None)
            key = args["key"]
            if key:
                self.admissions.append((tip, key))
                if key == "c" * 128:
                    return dict(available=False, found=False)
                value["model"] = dict(model=key, effectiveAdmissionYes=None if key == OLD else False,
                                      miningAuthorized=False)
                if key == smol.CLASS:
                    value["model"].update(self.cohort.binding)
                if tip == NEW:
                    value.update(self.cohort.admission_override)
        else:
            assert args["view"] == "tb1-common-candidates"
            self.keys.append(args["key"])
            point, exposure, limit = args["key"].split("/")
            if self.index == 3 and int(exposure) == AMOUNT and (point == OLD or self.cohort.always):
                raise RuntimeError(self.cohort.error)
            seats = [] if point == OLD else [dict(operator="f"*128, transactionId="d"*128, index=0)]
            value = dict(point=point, exposureSompi=int(exposure), maxCandidates=int(limit),
                         commonRolesActive=True, seats=seats)
            if point == NEW and int(exposure) == AMOUNT:
                value.update(self.cohort.overrides)
        return dict(available=True, found=True, nowDaa=value.get("nowDaa", 30639), viewJson=json.dumps(value))


class CandidateObservations(unittest.TestCase):
    def setUp(self):
        self.cohort = SimpleNamespace(reads=0, error=probe.TB1_UNAVAILABLE, always=False, overrides={}, admission_override={})
        self.cohort.binding = dict(containerBinding=None, registeredTirInventoryRoot=smol.INVENTORY,
                                   activeContainerRegistrantBond=smol.REGISTRANT_BOND)
        self.cohort.binding_facts = {}
        self.cohort.binding_coin = {}
        self.cohort.detail = {}
        self.peers = [Peer(self.cohort, i) for i in range(4)]

    def collect(self, amount=AMOUNT, models=None, *, binding=False):
        def observed(peers, tip, **kwargs):
            sample = snapshot(30639, 30639, tip)
            if kwargs.get("include_parent_daa"):
                sample["checkpoint"]["parentDaa"] = 30638
            if kwargs.get("include_selected_daa"):
                for node in sample["nodes"]:
                    node["selectedDaa"] = 30639
            return sample
        def parent(peer, block):
            self.assertEqual(block, "b"*128)
            return dict(block=block, daa=30638, blue=30738)
        with patch.object(probe, "observe", observed), patch.object(probe, "selected", parent), \
                patch.object(probe, "read_committed_court_rows", return_value={b"unrelated": b"record"}):
            return probe.collect(self.peers, exposure_sompi=amount, model_ids=models, smol_binding=binding)

    def test_binding_opt_in_preserves_default_capture(self):
        with self.assertRaisesRegex(ValueError, "smol_binding_needs_smol_model"):
            self.collect(None, [OLD], binding=True)
        self.assertEqual(self.cohort.reads, 0)
        view = self.collect(None, [smol.CLASS])["views"][0]
        self.assertNotIn("smolBinding", view)
        self.assertNotIn("containerBinding", view["modelAdmissions"][smol.CLASS]["model"])

    def test_binding_unbound_and_address_different(self):
        self.assertEqual(probe.registrant_address(bytes.fromhex(smol.SCRIPT[10:-4])), smol.ADDRESS)
        result = self.collect(None, [smol.CLASS], binding=True)
        self.assertEqual(result["candidateReadAttempts"], 2)
        self.assertEqual(result["reasons"], [
            "no_mad2_authority_before_original_expiry", "mad2_service_bond_not_in_common_inventory"])
        for view in result["views"]:
            read = view["smolBinding"]
            self.assertEqual(read["containerStatus"], "unbound")
            self.assertTrue(read["inventoryMatches"] and read["activeBondMatches"])
            self.assertIs(read["activeAddressMatches"], False)
            self.assertEqual(len(read["feeCandidates"]), 2)
            for coin in read["feeCandidates"]:
                self.assertTrue(coin["expectedScriptMatches"] and coin["amountMatches"])
                self.assertIs(coin["activeRegistrantScriptMatches"], False)
            self.assertFalse(read["feeInputSelected"] or read["signingAuthorized"] or read["spendabilityProven"])

    def test_matching_container_fee_and_key_do_not_authorize(self):
        self.cohort.binding["containerBinding"] = dict(containerRoot=smol.CONTAINER, boundDaa=30639)
        payload = probe.blake2b(bytes.fromhex("ab"*2592), key=b"kaspa-pq-v2/address/mldsa87").digest()
        with patch.multiple(smol, ADDRESS=probe.registrant_address(payload), SCRIPT="000076c440"+payload.hex()+"88a6"):
            report = self.collect(None, [smol.CLASS], binding=True)
        row = report["views"][0]["smolBinding"]
        self.assertEqual(row["containerStatus"], "matching")
        self.assertTrue(row["activeAddressMatches"] and row["feeCandidates"][0]["activeRegistrantScriptMatches"])
        self.assertFalse(row["enrollmentEligibilityProven"] or row["signingAuthorized"])

    def test_binding_requires_full_collateral_even_above_service_principal(self):
        self.cohort.detail["collateralSompi"] = AMOUNT + 1
        report = self.collect(None, [smol.CLASS], binding=True)
        self.assertIn("mad2_service_utxo_below_collateral", report["reasons"])
        self.assertNotIn("mad2_service_utxo_absent_or_below_principal", report["reasons"])
        rows = report["authorityObservation"]["mad2Funding"]["seats"]
        self.assertFalse(rows[0]["coversCollateral"])
        self.assertTrue(rows[1]["coversCollateral"])
        self.assertFalse(any(row["freezeVerified"] for row in rows))

    def test_service_details_validate_identity_clock_and_integer_fields(self):
        for k, v in (("bond", OLD+":0"), ("nowDaa", 30639), ("operatorId", "0"*128),
                     ("version", True), ("collateralSompi", True), ("registeredDaa", False)):
            with self.subTest(k=k), patch.dict(self.cohort.detail, {k:v}), self.assertRaises(ValueError):
                self.collect(None, [smol.CLASS], binding=True)

    def test_service_bond_status_registration_and_distinct_operators(self):
        self.cohort.detail.update(operatorId="2"*128, status="retiring", registeredDaa=30640)
        report = self.collect(None, [smol.CLASS], binding=True)
        self.assertIn("mad2_service_repeated_operator", report["reasons"])
        self.assertIn("mad2_service_status_or_collateral", report["reasons"])

    def test_binding_unobserved_foreign_and_conflicting(self):
        self.cohort.binding.clear()
        self.cohort.binding_facts["available"] = False
        read = self.collect(None, [smol.CLASS], binding=True)["views"][0]["smolBinding"]
        self.assertEqual(read["containerStatus"], "unobserved")
        self.assertIsNone(read["activeAddressMatches"])
        self.assertIsNone(read["inventoryMatches"])
        self.cohort.binding_facts.clear()
        self.cohort.binding.update(activeContainerRegistrantBond=OLD+":1", registeredTirInventoryRoot=OLD,
                                   containerBinding=dict(containerRoot=NEW, boundDaa=30635))
        self.cohort.binding_coin.update(amount=1, scriptHex="00")
        read = self.collect(None, [smol.CLASS], binding=True)["views"][0]["smolBinding"]
        self.assertEqual(read["containerStatus"], "conflicting")
        self.assertFalse(read["inventoryMatches"] or read["activeBondMatches"])
        self.assertIsNone(read["activeAddressMatches"])
        first = read["feeCandidates"][0]
        self.assertFalse(first["expectedScriptMatches"] or first["amountMatches"])
        self.assertIsNone(first["activeRegistrantScriptMatches"])

    def test_binding_refuses_wrong_points_types_and_peer_disagreement(self):
        for row, change in ((self.cohort.binding, dict(containerBinding=dict(containerRoot=OLD, boundDaa=30640))),
                            (self.cohort.binding, dict(containerBinding=dict(containerRoot=OLD, boundDaa=True))),
                            (self.cohort.binding_facts, dict(chainPoint=OLD)),
                            (self.cohort.binding_facts, dict(daaScore=30638)),
                            (self.cohort.binding_facts, dict(bondRegisteredPubkey="aa")),
                            (self.cohort.binding_coin, dict(scriptVersion=False)),
                            (self.cohort.binding_coin, dict(outpoint=smol.CONSENT_FEE_INPUT))):
            with self.subTest(change=change), patch.dict(row, change), self.assertRaises(ValueError):
                self.cohort.reads = 1
                self.collect(None, [smol.CLASS], binding=True)
        original = self.peers[0].call
        def other_peer(method, args=None):
            data = original(method, args)
            if method == "getPalwProducerFacts":
                data["bondRegisteredPubkey"] = "13"*2592
            return data
        with patch.object(self.peers[0], "call", other_peer), self.assertRaisesRegex(ValueError, "authority_views_disagree"):
            self.collect(None, [smol.CLASS], binding=True)

    def test_model_probes_retry_as_a_group_at_the_service_amount(self):
        ids = [OLD, NEW, "c" * 128]
        result = self.collect(None, ids)
        for peer in self.peers:
            self.assertEqual(peer.admissions, [(tip, k) for tip in (OLD, NEW) for k in ids])
        report = result["authorityObservation"]
        self.assertEqual((report["serviceBondSompi"], report["candidatesAtServiceBond"]), (AMOUNT, 1))
        self.assertFalse(report["enrolled"])
        self.assertEqual(report["originalEnrollmentBlocker"], "original_service_term_expired")
        models = report["modelAdmissions"]
        self.assertIsNone(models[OLD]["effectiveAdmissionYes"])
        self.assertIs(models[NEW]["effectiveAdmissionYes"], False)
        self.assertIs(models[NEW]["miningAuthorized"], False)
        self.assertEqual(models[ids[2]], {"status": "unavailable"})
        self.assertIn("incomplete_model_admission_observation", result["reasons"])

    def service_capture(self):
        # The public provisional TB1 order is 7/0/5/6. MAD2 uses 0/5/7/6.
        roster = probe.pinned_document("testnet12-tb1-successor-public/candidate-bindings.json",
                                       "232d7121f9c9b378747583e8e104f632a63bb19a039f85c48e8bb1fa7e5ee841")
        self.cohort.overrides["seats"] = [{k: r[k] for k in ("operator", "transactionId", "index")}
                                          for r in roster["seats"]]
        return self.collect(None, [NEW])

    def test_funding_matches_outpoints_not_provisional_indices(self):
        report = self.service_capture()
        review = report["authorityObservation"]["mad2Funding"]
        self.assertEqual(review["requiredTotalSompi"], 80_661_332_052)
        self.assertEqual([int(r["outpoint"].split(":")[1]) for r in review["seats"]], [0, 5, 7, 6])
        self.assertEqual([r["commonCandidateOperator"] for r in review["seats"]],
                         [self.cohort.overrides["seats"][i]["operator"] for i in [1, 2, 0, 3]])
        self.assertTrue(review["consentFeeAmountScriptAndPriorDaaMatch"])
        self.assertFalse(review["enrollmentEligibilityProven"])
        self.assertFalse(review["ownerIndependenceProven"])
        self.assertEqual(report["reasons"], ["no_mad2_authority_before_original_expiry"])

    def test_new_capture_cannot_omit_funding_or_parent_history(self):
        report = self.service_capture()
        at, peers, _ = probe.gate.snapshot(report["before"])

        def summary():
            return probe.gate.authority_summary(report, peers, at, probe.gate.ORIGINAL_SERVICE_END, [])

        with patch.dict(report, admissionCaptureVersion=True), self.assertRaises(ValueError):
            summary()
        for v in report["views"]:
            del v["mad2Funding"]
        with self.assertRaisesRegex(ValueError, "missing_service_funding_or_history"):
            summary()
        del report["admissionCaptureVersion"]
        self.assertNotIn("mad2Funding", summary())
        report = self.service_capture()
        for p in report["committedParent"]:
            del p["mad2History"]
        with self.assertRaisesRegex(ValueError, "missing_service_funding_or_history"):
            summary()

    def test_parent_scores_must_match_the_authenticated_history_and_both_captures(self):
        report = self.service_capture()
        self.assertEqual(report["admissionCaptureVersion"], 3)
        history = report["authorityObservation"]["parentMad2History"]
        self.assertEqual((history["parent"], history["daa"], history["blue"]), ("b"*128, 30638, 30738))
        self.assertFalse(history["enrollmentEligibilityProven"])
        at, peers, _ = probe.gate.snapshot(report["before"])

        def review(doc):
            return probe.gate.authority_summary(doc, peers, at, probe.gate.ORIGINAL_SERVICE_END, [])

        for change in (dict(block=NEW), dict(daa=30639), dict(daa=30638.0), dict(blue=30739), dict(blue=True)):
            doc = deepcopy(report)
            for parent in doc["committedParent"]:
                parent["selectedParent"].update(change)
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "mad2_parent"):
                review(doc)
        doc = deepcopy(report)
        doc["committedParent"][0]["selectedParent"]["blue"] -= 1
        with self.assertRaisesRegex(ValueError, "parent_views_disagree"):
            review(doc)
        for side in ("before", "after"):
            doc = deepcopy(report)
            doc[side]["nodes"][1]["selectedDaa"] += 1
            with self.assertRaisesRegex(ValueError, "mad2_parent_header_mismatch"):
                review(doc)
            doc = deepcopy(report)
            doc[side]["checkpoint"]["parentDaa"] = 30638.0
            with self.assertRaisesRegex(ValueError, "mad2_parent_header_mismatch"):
                review(doc)
        for parent in report["committedParent"]:
            del parent["selectedParent"]
        with self.assertRaisesRegex(ValueError, "missing_mad2_parent_scores"):
            review(report)
        report["admissionCaptureVersion"] = 2
        self.assertNotIn("daa", review(report)["parentMad2History"])

    def test_first_enrollment_expiry_uses_parent_not_the_tip_or_next_block(self):
        report = self.service_capture()
        manifest = probe.ROOT / "docs/evidence/palw/testnet12-mad2-service-seats-public.json"
        profile = assemble(probe.gate.OLD_CUT, manifest.read_bytes())
        del report["authorityObservation"]
        for daa, expired in ((28713, False), (28714, True)):
            for side in ("before", "after"):
                report[side]["checkpoint"]["parentDaa"] = daa
            for parent in report["committedParent"]:
                parent["selectedParent"]["daa"] = daa
            diagnostic = probe.gate.mad2_diagnostic(profile, report)
            first = diagnostic["authorityChecks"]["firstEnrollment"]
            self.assertTrue(diagnostic["authorityObservation"]["originalTermExpiredAtNextDaa"])
            self.assertIs(first["originalTermExpiredAtCommittedParent"], expired)
            self.assertFalse(first["parentHistoryMarkersPresent"])
            self.assertFalse(first["crossingParentVerified"])
            self.assertFalse(first["enrollmentEligibilityProven"])
        report["admissionCaptureVersion"] = 2
        for parent in report["committedParent"]:
            del parent["selectedParent"]
        diagnostic = probe.gate.mad2_diagnostic(profile, report)
        self.assertIsNone(diagnostic["authorityChecks"]["firstEnrollment"]["originalTermExpiredAtCommittedParent"])
        # Saved JSON does not share nested dictionaries with the source rows.
        report["authorityObservation"] = deepcopy(diagnostic["authorityObservation"])
        report["authorityObservation"]["parentMad2History"]["counts"]["registration"] = False
        with self.assertRaisesRegex(ValueError, "mad2_summary_changed"):
            probe.gate.mad2_diagnostic(profile, report)

    def test_funding_rejects_ambiguous_inventory(self):
        self.service_capture()
        seats = self.cohort.overrides["seats"]
        for change in (dict(index=True), dict(operator=seats[1]["operator"]), dict(operator="invalid"),
                       dict(index=seats[1]["index"])):
            self.cohort.reads = 0
            with patch.dict(seats[0], change), self.assertRaises(ValueError):
                self.collect(None, [NEW])

    def test_funding_rejects_unpinned_or_malformed_reads(self):
        report = self.service_capture()
        at, peers, virtual = probe.gate.snapshot(report["before"])
        cp = report["before"]["checkpoint"]
        view = report["views"][0]
        data = view["mad2Funding"]
        reply = data["reads"]
        coins = reply["outpoints"]
        for obj, change in ((reply, dict(sink=OLD)), (reply, dict(virtualDaa=30640)),
                            (reply, dict(available=1)), (reply, dict(outpoints=coins[::-1])),
                            (coins[0], dict(amount=True)), (coins[0], dict(present=False)),
                            (data["pool"], dict(seats=[]))):
            with patch.dict(obj, change), self.assertRaises(ValueError):
                funding.review(data, view[str(AMOUNT)], cp, virtual, probe.gate.OLD_CUT, [])
        coins[1]["amount"] += 1
        with self.assertRaisesRegex(ValueError, "authority_views_disagree"):
            probe.gate.authority_summary(report, peers, at, probe.gate.ORIGINAL_SERVICE_END, [])

    def test_absent_underfunded_and_changed_fee_are_not_authorization(self):
        view = self.collect(None, [NEW])
        self.assertIn("mad2_service_bond_not_in_common_inventory", view["reasons"])
        for v in view["views"]:
            coins = v["mad2Funding"]["reads"]["outpoints"]
            coins[0].update(present=False, amount=0)
            coins[1]["amount"] = AMOUNT - 1
            coins[-1]["scriptHex"] = "00"
        at, peers, _ = probe.gate.snapshot(view["before"])
        reasons = []
        review = probe.gate.authority_summary(view, peers, at, probe.gate.ORIGINAL_SERVICE_END, reasons)["mad2Funding"]
        self.assertIsNone(review["seats"][0]["amountSompi"])
        self.assertEqual(review["seats"][1]["amountSompi"], AMOUNT - 1)
        self.assertFalse(review["consentFeeAmountScriptAndPriorDaaMatch"])
        self.assertIn("mad2_service_utxo_absent_or_below_principal", reasons)
        self.assertIn("mad2_consent_fee_candidate_missing_or_changed", reasons)

    def test_parent_history_is_distinct_from_current_readiness(self):
        gate = probe.gate
        capture = self.collect(None, [NEW])
        summary = capture["authorityObservation"]["parentMad2History"]
        cp = capture["before"]["checkpoint"]
        self.assertEqual((summary["parent"], summary["stateRoot"]), (cp["parent"], cp["parentStateRoot"]))
        self.assertIs(summary["markersPresent"], False)
        self.assertIs(summary["enrollmentEligibilityProven"], False)
        self.assertIsNone(gate.parent_history({"count": 1}, cp))
        capture["committedParent"][0]["mad2History"]["authority"] = 1
        with self.assertRaisesRegex(ValueError, "parent_views_disagree"):
            gate.authority_summary(capture, gate.snapshot(capture["before"])[1], gate.snapshot(capture["before"])[0],
                                   gate.ORIGINAL_SERVICE_END, [])

    def test_parent_history_includes_every_service_prefix_and_exact_boundary(self):
        gate = probe.gate
        rows = {key: b"" for key in (b"mad2-authority", b"MAD2/first-registration/v1", b"MAD2/first-boundary/v1",
                                    b"MAD2/generation/1", b"MAD2/generation-keys/1", b"MAD2/service-seat/1",
                                    b"MAD2/service-release/1", b"MAD2/member-activity/1", b"MAD2/service-seat/2",
                                    b"mad2-authority-extra", b"MAD2/first-boundary/v10")}
        self.assertEqual(gate.history_counts(rows), dict(authority=1, registration=1, boundary=1, generation=1,
                                                        opening=1, seat=2, due=1, activity=1))
        capture = self.collect(None, [NEW])
        for row in capture["committedParent"]:
            row.update(count=len(rows), mad2History=gate.history_counts(rows))
        at, peers, _ = gate.snapshot(capture["before"])
        reasons = []
        result = gate.authority_summary(capture, peers, at, gate.ORIGINAL_SERVICE_END, reasons)
        self.assertIn("parent_mad2_history_requires_review", reasons)
        self.assertTrue(result["parentMad2History"]["markersPresent"])
        for invalid in (dict(seat=True), dict(authority=2), dict(due=-1), dict(other=0), dict(opening=99)):
            with self.assertRaisesRegex(ValueError, "invalid_mad2_history_counts"):
                gate.parent_history(dict(count=len(rows), mad2History=dict(gate.history_counts(rows), **invalid)),
                                    capture["before"]["checkpoint"])

    def test_model_read_requires_matching_clock_tip_authority_and_identity(self):
        for change in (dict(selectedBlock=OLD), dict(selectedDaa=30638), dict(nowDaa=30641),
                       dict(selectedDaa=30639.0), dict(nowDaa=30640.0),
                       dict(authorityEnrolled=True, authority={}), dict(model={"model": OLD})):
            self.cohort.reads = 0
            self.cohort.admission_override = change
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.collect(None, [NEW])

    def test_reject_ambiguous_request_before_observing(self):
        for amount, ids in ((1, [OLD]), (None, [OLD, OLD]), (None, []), (None, ["invalid"])):
            with self.assertRaises(ValueError):
                self.collect(amount, ids)
        self.assertEqual(self.cohort.reads, 0)

    @unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires roles92")
    def test_roles92_model_responses_at_the_recorded_tip(self):
        raw = (Path(os.environ["T12_EPOCH_ROOT"]) / "fence-1235/roles92/live.json").read_bytes()
        self.assertEqual(probe.sha256(raw).hexdigest(), "6d006905070959d9b7c5ab50dbc7d1648d186dde0157299e98509df8da40b70a")
        live = json.loads(raw)
        self.assertEqual(set(live), set("abcd"))
        ids = sorted(live["a"]["admission"])
        self.assertEqual(len(ids), 7)
        for capture in live.values():
            def call(method, params):
                self.assertEqual((method, params["view"]), ("getPalwFenceSchedule", "mad2-admission"))
                row = capture["admission"][params["key"]] if params["key"] else capture["governance"]
                return dict(row, viewJson=json.dumps(row["data"]))

            peer = SimpleNamespace(call=call)
            mad = probe.admission_read(peer, "")
            self.assertEqual(capture["first"], capture["last"])
            self.assertEqual(mad["selectedBlock"], live["a"]["first"]["sink"])
            self.assertEqual((mad["selectedDaa"], mad["nowDaa"]), (30757, 30758))
            self.assertIs(mad["authorityEnrolled"], False)
            pool = probe.candidate_summary(capture["checkPool"]["data"], mad["selectedBlock"], str(AMOUNT), {"seats": []})
            self.assertEqual(pool["seats"], 24)
            rows = {k: probe.admission_read(peer, k) for k in ids}
            for model in probe.gate.model_summary(ids, rows, mad).values():
                self.assertIsNone(model["effectiveAdmissionYes"])
                self.assertIs(model["miningAuthorized"], False)

    def test_same_daa_replacement_rechecks_every_amount_on_every_peer(self):
        result = self.collect()
        self.assertEqual(result["candidateReadAttempts"], 2)
        self.assertEqual(result["additionalExposureSompi"], AMOUNT)
        self.assertEqual(result["before"]["checkpoint"]["block"], NEW)
        for peer, view in zip(self.peers, result["views"]):
            self.assertEqual(peer.keys, [f"{block}/{n}/4096" for block in (OLD, NEW) for n in (1, 100000000, AMOUNT)])
            self.assertEqual(view[str(AMOUNT)]["seats"], 1)

    def test_unknown_failure_does_not_retry(self):
        self.cohort.error += " unrelated"
        with self.assertRaises(RuntimeError):
            self.collect()
        self.assertEqual(self.cohort.reads, 1)

    def test_second_would_block_does_not_publish_partial_observation(self):
        self.cohort.always = True
        with self.assertRaises(RuntimeError):
            self.collect()
        self.assertEqual(self.cohort.reads, 2)

    def test_reject_wrong_tip_or_terms_after_retry(self):
        for replacement in (dict(point=OLD), dict(exposureSompi=1), dict(maxCandidates=4)):
            with self.subTest(fields=list(replacement)):
                self.cohort.reads = 0
                self.cohort.overrides = replacement
                with self.assertRaisesRegex(ValueError, "candidate_probe_mismatch"):
                    self.collect()

    def test_original_diagnostic_and_invalid_terms(self):
        for bad in (True, 0, -1, 2**64):
            with self.assertRaises(ValueError):
                self.collect(bad)
        self.assertEqual(self.cohort.reads, 0)
        self.assertNotIn("additionalExposureSompi", self.collect(None))
        self.assertEqual(self.cohort.reads, 1)
