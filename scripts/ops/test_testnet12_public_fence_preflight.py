from contextlib import redirect_stdout
from copy import deepcopy
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import unittest
from unittest.mock import patch

import testnet12_public_fence_preflight as gate
from assemble_testnet12_paid_profile import assemble


def snapshot(daa, virtual, block):
    cp = dict(gate.IDENTITY, block=block, parent="b" * 128, blue=daa + 100,
              daa=daa, palwCommitment="c" * 128, parentStateRoot="c" * 128, utxoCommitment="d" * 128)
    nodes = [dict(gate.IDENTITY, peer=str(i), importEpoch=0, sink=block, virtualDaa=virtual)
             for i in range(4)]
    return dict(observedAt="2026-12-13T07:42:09+00:00", nodes=nodes, checkpoint=cp)


class PublicFenceTests(unittest.TestCase):
    def setUp(self):
        manifest = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-mad2-service-seats-public.json"
        self.profile = assemble(24618, manifest.read_bytes())
        self.before = snapshot(29212, 29213, "a" * 128)
        current = snapshot(29214, 29214, "e" * 128)
        committee = dict(network="testnet-12", commonRolesActivationDaa=24618, nowDaa=29214,
                         selectedTip="e" * 128, selectedTipBlueScore=29314, initialRecovery={"state": "absent"})
        fact = dict(round=None, count=91, committee=committee)
        self.live = dict(before=current, after=deepcopy(current), diagnosticOnly=True,
                         committedParent=[deepcopy(fact) for _ in range(4)])

    def diagnose(self):
        return gate.diagnose(self.profile, self.before, self.live)

    def test_saved_state_blockers(self):
        report = self.diagnose()
        self.assertEqual(report["candidateDaa"], 29413)
        for reason in ("initial_recovery_not_authorized", "current_handover_missing",
                       "legacy_mad2_service_expired", "selected_freeze_missing", "unsigned_successor_unconfirmed"):
            self.assertIn(reason, report["reasons"])
        for phase, window, bound in (("data", 6872, 2474099), ("filing", 1144, 412019), ("adjudication", 8, 3059)):
            self.assertEqual(report["court"][phase]["legacyDaa"], window)
            self.assertEqual(report["court"][phase]["lowerBoundDaa"], bound)
            self.assertIn("legacy_court_" + phase + "_insufficient", report["reasons"])

    def test_moving_or_inconsistent_observation(self):
        for key, value in (("peer", "1"), ("peer", "new"), ("params", "0" * 64),
                           ("schedule", "1" * 64), ("genesis", "a" * 128), ("sink", "a" * 128),
                           ("virtualDaa", 29215), ("importEpoch", 1)):
            with self.subTest(key=key), patch.dict(self.live["after"]["nodes"][0], {key: value}):
                with self.assertRaises(ValueError):
                    self.diagnose()
        self.live["after"]["checkpoint"]["blue"] += 1
        with self.assertRaisesRegex(ValueError, "checkpoint_changed"):
            self.diagnose()

    def test_committee_disagreement_and_wrong_branch(self):
        facts = self.live["committedParent"]
        facts[0]["committee"]["selectedTip"] = "a" * 128
        with self.assertRaisesRegex(ValueError, "parent_views_disagree"):
            self.diagnose()
        for fact in facts:
            fact["committee"]["selectedTip"] = "a" * 128
        with self.assertRaisesRegex(ValueError, "committee_checkpoint_mismatch"):
            self.diagnose()

    def test_no_rolling_candidate_or_signed_successor(self):
        for node in self.live["after"]["nodes"]:
            node["virtualDaa"] = 29413
        for fact in self.live["committedParent"]:
            fact.update(round="f" * 128, epoch=2, assignment="1" * 128, freezePresent=True, selected=True,
                        successor="2" * 128, keys=[], keyPoints=[3])
        result = self.diagnose()
        self.assertEqual(result["candidateDaa"], 29413)
        self.assertIn("candidate_reached_reobserve_and_redecide", result["reasons"])
        self.assertIn("unsigned_successor_unconfirmed", result["reasons"])
        self.assertNotIn("current_handover_missing", result["reasons"])

    def test_original_mad2_term_uses_the_next_possible_block_and_distinguishes_existing_authority(self):
        until = self.profile["palw_common_duty"]["model_governance"]["service_until_exclusive"]
        self.assertEqual(until, 28714)
        for daa, virtual, enrolled, expected in (
            (28712, 28712, False, "original_term_not_expired_unenrolled"),
            (28712, 28712, True, "authority_present"),
            (28712, 28714, False, "original_term_closed_unenrolled"),
            (28713, 28713, False, "original_term_closed_unenrolled"),
            (28713, 28713, True, "authority_present"),
            (28714, 28714, False, "original_term_closed_unenrolled"),
            (28714, 28714, True, "authority_present"),
            (30533, 30534, False, "original_term_closed_unenrolled"),
            (30533, 30534, True, "authority_present"),
        ):
            with self.subTest(daa=daa, virtual=virtual, enrolled=enrolled):
                block = "7" * 128
                current = snapshot(daa, virtual, block)
                timestamp, peers, _ = gate.snapshot(current)
                tb1 = dict(nowDaa=daa, selectedTip=block, commonRolesActivationDaa=24618,
                           timingInput="verified_plan", initialRecovery={"state": "absent"})
                mad = dict(nowDaa=max(daa + 1, virtual), selectedDaa=daa, selectedBlock=block,
                           kind="palwMad2Admission", authorityEnrolled=enrolled,
                           authority=(dict(block="c"*128, rosterMarker="d"*128, version=1,
                                           policy=self.profile["palw_common_duty"]["model_governance"]["policy_id"])
                                      if enrolled else None))
                row = dict(tb1=tb1, mad2=mad)
                for key in ("1", "100000000"):
                    row[key] = dict(seats=24, active=True, digest="9" * 64)
                capture = dict(before=current, after=deepcopy(current), diagnosticOnly=True,
                               views=[deepcopy(row) for _ in range(4)])
                reasons = []
                summary = gate.authority_summary(capture, peers, timestamp, until, reasons)
                self.assertEqual(summary["originalEnrollmentStatus"], expected)
                self.assertEqual(summary["originalServiceUntilExclusive"], until)
                self.assertFalse(summary["candidateSelectionProven"])
                self.assertEqual("no_mad2_authority_before_original_expiry" in reasons,
                                 expected == "original_term_closed_unenrolled")
                self.assertNotIn("modelAdmissions", summary)
                key = "f" * 128
                capture.update(modelIds=[key], additionalExposureSompi=gate.SERVICE_BOND_SOMPI)
                for view in capture["views"]:
                    view[str(gate.SERVICE_BOND_SOMPI)] = dict(seats=12, active=True, digest="8" * 64)
                    for exposure in ("1", "100000000", str(gate.SERVICE_BOND_SOMPI)):
                        view[exposure].update(point=block, nowDaa=daa, exposureSompi=int(exposure))
                    view["modelAdmissions"] = {key: dict(mad, model=dict(model=key, effectiveAdmissionYes=True,
                                                                         miningAuthorized=False))}
                with self.assertRaisesRegex(ValueError, "missing_committee_observation"):
                    gate.mad2_diagnostic(self.profile, capture)
                committee = dict(tb1, network="testnet-12", selectedTipBlueScore=current["checkpoint"]["blue"])
                capture["committedParent"] = [dict(count=9, round=None, committee=committee) for _ in range(4)]
                with patch.dict(committee, selectedTip="8" * 128), self.assertRaisesRegex(ValueError, "committee_checkpoint_mismatch"):
                    gate.mad2_diagnostic(self.profile, capture)
                with patch.dict(committee, initialRecovery={"state": "inactive"}), self.assertRaisesRegex(ValueError, "committee_recovery_mismatch"):
                    gate.mad2_diagnostic(self.profile, capture)
                report = gate.mad2_diagnostic(self.profile, capture)["authorityObservation"]
                self.assertEqual(report["nextDaa"], max(daa + 1, virtual))
                self.assertEqual(report["originalTermExpiredAtNextDaa"], report["nextDaa"] >= until)
                self.assertEqual(report["originalTermExpiredAtSelectedDaa"], daa >= until)
                self.assertEqual(report["originalEnrollmentBlocker"],
                                 "authority_present" if enrolled else
                                 "original_service_term_expired" if report["nextDaa"] >= until else None)
                self.assertEqual(report["candidatesAtServiceBond"], 12)
                self.assertIs(report["modelAdmissions"][key]["effectiveAdmissionYes"], True)
                self.assertIs(report["modelAdmissions"][key]["miningAuthorized"], False)
                if daa == 28713 and not enrolled:
                    capture["authorityObservation"] = report
                    profile = (json.dumps(self.profile, indent=2) + "\n").encode()
                    argv = ["gate", "--profile", "profile", "--mad2", "--live", "live"]
                    for changed, code in ((False, 1), (True, 2)):
                        if changed:
                            report["candidatesAtServiceBond"] = 24
                        inputs = [profile, json.dumps(capture).encode()]
                        out = StringIO()
                        with patch("sys.argv", argv), patch.object(Path, "read_bytes", side_effect=inputs), redirect_stdout(out):
                            self.assertEqual(gate.main(), code)
                        result = json.loads(out.getvalue())
                        self.assertIs(result["activationAllowed"], False)
                        self.assertNotIn("candidateDaa", result)

    def test_missing_vote_is_not_an_explicit_null_or_a_no(self):
        key = "f" * 128
        mad = dict(kind="palwMad2Admission", selectedBlock="a" * 128, selectedDaa=30757, nowDaa=30758,
                   authorityEnrolled=False, authority=None)
        model = dict(model=key, miningAuthorized=False)
        rows = {key: dict(mad, model=model)}
        self.assertEqual(gate.model_summary([key], rows, mad)[key], dict(status="incomplete", miningAuthorized=False))
        for field, invalid in (("effectiveAdmissionYes", 0), ("miningAuthorized", None)):
            with patch.dict(model, {field: invalid}), self.assertRaisesRegex(ValueError, "invalid_model_admission_value"):
                gate.model_summary([key], rows, mad)
        with self.assertRaisesRegex(ValueError, "model_set_changed"):
            gate.model_summary([key, "b" * 128], rows, mad)

    def enrollment_capture(self):
        doc = deepcopy(self.live)
        profile = self.profile["palw_common_duty"]["model_governance"]
        key = "f" * 128
        doc.update(modelIds=[key], additionalExposureSompi=gate.SERVICE_BOND_SOMPI)
        receipt = dict(block="1"*128, rosterMarker="2"*128, policy=profile["policy_id"], version=1)
        mad = dict(kind="palwMad2Admission", authorityEnrolled=True, authority=receipt,
                   selectedBlock="e"*128, selectedDaa=29214, nowDaa=29215)
        view = dict(mad2=mad, tb1=dict(doc["committedParent"][0]["committee"], timingInput="verified_plan"),
                    modelAdmissions={key:dict(mad, model=dict(model=key, effectiveAdmissionYes=True,
                                                             miningAuthorized=False))})
        for amount in (1, 100000000, gate.SERVICE_BOND_SOMPI):
            view[str(amount)] = dict(point=mad["selectedBlock"], nowDaa=29214, exposureSompi=amount,
                                     active=True, seats=4, digest="9"*64)
        doc["views"] = [deepcopy(view) for _ in range(4)]
        return doc

    def test_enrollment_receipt_must_exist_and_match_each_model_with_strict_types(self):
        for bad in ({}, dict(version=True), dict(version=-1), dict(version=2**64),
                    dict(block=None), dict(rosterMarker="0"*128), dict(policy="f"*64)):
            doc = self.enrollment_capture()
            for v in doc["views"]:
                r = v["mad2"]["authority"]
                if bad:
                    r.update(bad)
                else:
                    r.clear()
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "invalid_mad2_authority_receipt"):
                gate.mad2_diagnostic(self.profile, doc)
        doc = self.enrollment_capture()
        for v in doc["views"]:
            row = v["modelAdmissions"][doc["modelIds"][0]]
            row["authority"] = dict(row["authority"], version=True)
        with self.assertRaisesRegex(ValueError, "invalid_mad2_authority_receipt"):
            gate.mad2_diagnostic(self.profile, doc)

    def test_expired_original_term_cannot_date_a_receipt_or_prove_mining(self):
        for state in ("absent", "inactive", "unavailable"):
            doc = self.enrollment_capture()
            for v, parent in zip(doc["views"], doc["committedParent"]):
                v["tb1"]["initialRecovery"] = parent["committee"]["initialRecovery"] = dict(state=state)
            result = gate.mad2_diagnostic(self.profile, doc)
            self.assertTrue(result["authorityObservation"]["originalTermExpiredAtNextDaa"])
            comparison = result["authorityChecks"]
            self.assertEqual(comparison["tb1InitialRecovery"], state)
            self.assertIs(comparison["matchesConfiguredPolicy"], True)
            self.assertIs(comparison["currentServiceTermVerified"], False)
            self.assertEqual(comparison["miningAuthorized"], 0)
            self.assertEqual(comparison["effectiveYes"], 1)
        for v in doc["views"]:
            v["mad2"]["authority"]["policy"] = "a"*128
        self.assertIs(gate.mad2_diagnostic(self.profile, doc)["authorityChecks"]["matchesConfiguredPolicy"], False)

    def test_general_preflight_detects_incomplete_common_recovery(self):
        for parent in self.live["committedParent"]:
            parent["committee"]["initialRecovery"] = dict(state="authorized", profile="commonBondDuties",
                                                           authorizationBlock="d"*128)
        with self.assertRaisesRegex(ValueError, "invalid_tb1_recovery"):
            self.diagnose()

    def test_malformed_tb1_receipt_cannot_be_counted_as_common_recovery(self):
        doc = self.enrollment_capture()
        record = dict(state="authorized", authorizationBlock="1"*128, profile="commonBondDuties",
                      generation=1, stableAnchor="2"*128, assignment="3"*128, suite="4"*128, roster="5"*128)
        for v, parent in zip(doc["views"], doc["committedParent"]):
            v["tb1"]["initialRecovery"] = parent["committee"]["initialRecovery"] = record
        result = gate.mad2_diagnostic(self.profile, doc)
        self.assertEqual(result["authorityChecks"]["tb1InitialRecovery"], "common_receipt_observed")
        for v in doc["views"]:
            v["tb1"]["initialRecovery"] = dict(record, generation=True)
        with self.assertRaisesRegex(ValueError, "committee_recovery_mismatch"):
            gate.mad2_diagnostic(self.profile, doc)
        for v in doc["views"]:
            v["tb1"]["initialRecovery"] = record
        for field, value in (("generation", True), ("generation", 0), ("generation", 2),
                             ("authorizationBlock", ""), ("stableAnchor", None),
                             ("assignment", 1), ("state", "future_unknown")):
            with patch.dict(record, {field: value}), self.assertRaisesRegex(ValueError, "invalid_tb1_recovery"):
                gate.mad2_diagnostic(self.profile, doc)

    def test_legacy_recovery_does_not_supply_a_common_duty_receipt(self):
        rounds = [dict(purpose=name, roundRef=str(i)*128, vssAndFreezeBlue=[1, 2, 3, 4, 5, 6+i],
                       releaseFromDaa=90+i, deadlineExclusiveDaa=120+i, freezePolicy="a"*128)
                  for i, name in enumerate(("EXEC", "PANEL", "ROLE"), 1)]
        receipt = dict(state="authorized", authorizationBlock="b"*128, successorPlanId="c"*128,
                       stableAnchor="d"*128, suite="e"*128, roster="f"*128,
                       roundsCommitment="3"*128, rounds=rounds)
        self.assertEqual(gate.recovery_observation(receipt), "legacy_receipt_observed")
        for field in ("stableAnchor", "suite", "roster", "roundsCommitment", "rounds"):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "invalid_tb1_recovery"):
                gate.recovery_observation({k:v for k, v in receipt.items() if k != field})
        for bad in (rounds[::-1], rounds[:2], [dict(rounds[0], releaseFromDaa=True), *rounds[1:]],
                    [dict(rounds[0], vssAndFreezeBlue=[1]*6), *rounds[1:]]):
            with self.assertRaisesRegex(ValueError, "invalid_tb1_recovery"):
                gate.recovery_observation(dict(receipt, rounds=bad))

    def test_distinct_authority_snapshot_never_silently_fills_the_activation_parent(self):
        current = snapshot(29220, 29220, "7" * 128)
        tb1 = dict(nowDaa=29220, selectedTip="7" * 128, commonRolesActivationDaa=24618,
                   timingInput="verified_plan", initialRecovery={"state": "absent"})
        mad = dict(nowDaa=29221, selectedDaa=29220, selectedBlock="7" * 128,
                   kind="palwMad2Admission", authority=None, authorityEnrolled=False)
        row = dict(tb1=tb1, mad2=mad)
        for key in ("1", "100000000"):
            row[key] = dict(seats=24, active=True, digest="9" * 64)
        capture = dict(before=current, after=deepcopy(current), diagnosticOnly=True,
                       views=[deepcopy(row) for _ in range(4)])
        result = gate.diagnose(self.profile, self.before, self.live, capture)
        self.assertEqual(result["court"]["inclusion"]["lowerBoundDaa"], 720)
        self.assertEqual(result["court"]["daa_per_service_unit"]["lowerBoundDaa"], 721)
        self.assertEqual(result["selectedCheckpoint"]["daa"], 29214)
        self.assertEqual(result["authorityObservation"]["daa"], 29220)
        self.assertIn("no_mad2_authority_before_original_expiry", result["reasons"])
        capture["views"][0]["mad2"]["authorityEnrolled"] = True
        with self.assertRaisesRegex(ValueError, "authority_views_disagree"):
            gate.diagnose(self.profile, self.before, self.live, capture)

    def test_pq_candidate_uses_only_one_stable_virtual_height(self):
        cp = self.live["before"]["checkpoint"]
        row = dict(tb1=dict(nowDaa=cp["daa"], selectedTip=cp["block"], commonRolesActivationDaa=24618,
                           timingInput="verified_plan", initialRecovery={"state": "absent"}),
                   mad2=dict(nowDaa=cp["daa"] + 1, selectedDaa=cp["daa"], selectedBlock=cp["block"],
                             kind="palwMad2Admission", authority=None, authorityEnrolled=False))
        for key in ("1", "100000000"):
            row[key] = dict(seats=24, active=True, digest="9" * 64)
        self.live["views"] = [deepcopy(row) for _ in range(4)]
        for side in ("before", "after"):
            for peer in self.live[side]["nodes"]:
                peer["virtualDaa"] = cp["daa"] + 1
        report = gate.pq_candidate(self.profile, self.live)
        self.assertEqual(report["candidateDaa"], cp["daa"] + 201)
        self.assertIsNone(report["activationParent"])
        self.assertIsNone(report["activationDescriptor"])
        self.assertIn("pq_recovery_and_capacity_unverified", report["reasons"])
        for key in ("virtualDaa", "importEpoch"):
            moving = deepcopy(self.live)
            for peer in moving["after"]["nodes"]:
                peer[key] += 1
            with self.assertRaisesRegex(ValueError, "pq_observation_changed"):
                gate.pq_candidate(self.profile, moving)
        for side in ("before", "after"):
            for peer in self.live[side]["nodes"]:
                peer["virtualDaa"] = 2**64 - 201
        with self.assertRaisesRegex(ValueError, "invalid_pq_candidate_height"):
            gate.pq_candidate(self.profile, self.live)

    def selected_capture(self, daa=29214):
        before = snapshot(daa, daa, "e" * 128)
        after = deepcopy(before)
        for sample in (before, after):
            for i, node in enumerate(sample["nodes"]):
                node.update(selectedDaa=daa, virtualDaa=daa + i)
        after["nodes"][0]["virtualDaa"] = daa + 100
        return dict(diagnosticOnly=True, before=before, after=after)

    def test_ordinary_release_target_does_not_select_consensus_rules(self):
        live = self.selected_capture()
        live["after"]["nodes"][1]["virtualDaa"] += 200
        profile = (json.dumps(self.profile, indent=2) + "\n").encode()
        out = StringIO()
        argv = ["gate", "--profile", "profile", "--release-100", "--live", "live"]
        with patch("sys.argv", argv), patch.object(Path, "read_bytes", side_effect=[
                profile, json.dumps(live).encode()]), redirect_stdout(out):
            self.assertEqual(gate.main(), 1)
        report = json.loads(out.getvalue())
        self.assertEqual(report["scope"], "ordinary_release")
        self.assertEqual(report["candidateDaa"], 29314)
        self.assertEqual(report["originSelectedDaa"], 29214)
        self.assertIs(report["deploymentAuthorized"], False)
        self.assertIs(report["activationAllowed"], False)
        self.assertIsNone(report["activationDescriptor"])
        self.assertIsNone(report["activationParent"])
        self.assertEqual(report["reasons"], ["release_acceptance_unverified", "deployment_approval_unverified"])

    def test_ordinary_release_requires_stable_import_and_selected_branch(self):
        for field, value in (("importEpoch", 1), ("selectedDaa", 29215), ("peer", "3")):
            live = self.selected_capture()
            live["after"]["nodes"][0][field] = value
            with self.assertRaises(ValueError):
                gate.release_selected_candidate(self.profile, live)
        live = self.selected_capture()
        live["after"]["checkpoint"]["block"] = "f" * 128
        for node in live["after"]["nodes"]:
            node["sink"] = "f" * 128
        with self.assertRaisesRegex(ValueError, "release_selected_observation_changed"):
            gate.release_selected_candidate(self.profile, live)
        with self.assertRaisesRegex(ValueError, "invalid_release_candidate_height"):
            gate.release_selected_candidate(self.profile, self.selected_capture(2**64 - 101))

    def test_pq_selected_candidate_uses_same_selected_daa_and_allows_distinct_virtual_daa(self):
        report = gate.pq_selected_candidate(self.profile, self.selected_capture())
        self.assertEqual(report["originSelectedDaa"], 29214)
        self.assertEqual(report["candidateDaa"], 29314)
        self.assertEqual(report["virtualDaaAfterByPeer"], {"0": 29314, "1": 29215, "2": 29216, "3": 29217})
        self.assertTrue(report["candidateOnly"])
        self.assertIsNone(report["activationParent"])
        self.assertIsNone(report["activationDescriptor"])

    def test_peer_order_does_not_mask_branch_changes_at_constant_daa(self):
        from itertools import permutations
        for order in permutations(range(4)):
            live = self.selected_capture()
            after = live['after']
            after['nodes'] = [after['nodes'][i] for i in order]
            result = gate.pq_selected_candidate(self.profile, live)
            self.assertEqual(result['candidateDaa'], 29314)
            self.assertIsNone(result['activationParent'])
            # All peers can agree again after a reorg at the same DAA.
            # The old observation still cannot serve as a stable pin.
            after['checkpoint']['block'] = 'f' * 128
            for node in after['nodes']:
                node['sink'] = after['checkpoint']['block']
            with self.assertRaisesRegex(ValueError, 'pq_selected_observation_changed'):
                gate.pq_selected_candidate(self.profile, live)

    def test_pq_selected_candidate_rejects_inconsistent_or_missing_observations(self):
        for field, value in (("selectedDaa", 29215), ("selectedDaa", True), ("sink", "a" * 128),
                             ("genesis", "d" * 128), ("params", "e" * 64), ("schedule", "f" * 64),
                             ("peer", "1"), ("importEpoch", 1), ("virtualDaa", 29213), ("virtualDaa", 2**64)):
            with self.subTest(field=field, value=value):
                live = self.selected_capture()
                live["after"]["nodes"][0][field] = value
                with self.assertRaises(ValueError):
                    gate.pq_selected_candidate(self.profile, live)
        for field in ("selectedDaa", "virtualDaa"):
            live = self.selected_capture()
            del live["after"]["nodes"][0][field]
            with self.subTest(missing=field), self.assertRaises(ValueError):
                gate.pq_selected_candidate(self.profile, live)
        live = self.selected_capture()
        live["before"]["nodes"].pop()
        with self.assertRaisesRegex(ValueError, "expected_four_nodes"):
            gate.pq_selected_candidate(self.profile, live)
        live = self.selected_capture()
        live["after"]["checkpoint"]["blue"] += 1
        with self.assertRaisesRegex(ValueError, "pq_selected_observation_changed"):
            gate.pq_selected_candidate(self.profile, live)

    def test_pq_selected_candidate_height_limit_and_no_cli_authorization(self):
        daa = 2**64 - 102
        self.assertEqual(gate.pq_selected_candidate(self.profile, self.selected_capture(daa))["candidateDaa"], daa + 100)
        with self.assertRaisesRegex(ValueError, "invalid_pq_candidate_height"):
            gate.pq_selected_candidate(self.profile, self.selected_capture(daa + 1))
        with self.assertRaisesRegex(ValueError, "invalid_pq_candidate_height"):
            gate.pq_selected_candidate(self.profile, self.selected_capture(24617))

        profile = (json.dumps(self.profile, indent=2) + "\n").encode()
        live = json.dumps(self.selected_capture()).encode()
        argv = ["gate", "--profile", "profile", "--pq-100", "--live", "live"]
        out = StringIO()
        with patch("sys.argv", argv), patch.object(Path, "read_bytes", side_effect=[profile, live]), redirect_stdout(out):
            self.assertEqual(gate.main(), 1)
        report = json.loads(out.getvalue())
        self.assertEqual(report["candidateDaa"], 29314)
        self.assertIs(report["activationAllowed"], False)
        self.assertEqual(report["status"], "blocked")

    def test_cli_never_authorizes(self):
        profile = (json.dumps(self.profile, indent=2) + "\n").encode()
        before = json.dumps(self.before).encode()
        live = json.dumps(self.live).encode()
        argv = ["gate", "--profile", "profile", "--before", "before", "--live", "live"]
        for inputs, code in (([profile, before, live], 1), ([profile + b" "], 2),
                             ([profile, before + b" "], 2), ([profile, before, b'{"a":1,"a":2}'], 2)):
            out = StringIO()
            with patch("sys.argv", argv), patch.object(Path, "read_bytes", side_effect=inputs), \
                    patch.object(gate, "BEFORE_SHA256", sha256(before).hexdigest()), redirect_stdout(out):
                self.assertEqual(gate.main(), code)
            report = json.loads(out.getvalue())
            self.assertIs(report["activationAllowed"], False)
            self.assertTrue(report["reasons"])
