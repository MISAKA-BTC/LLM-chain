#!/usr/bin/env python3
"""Meaningful offline counterexamples; all worker evidence is synthetic."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

import test_timing_analysis as oldtests
import timing_analysis_v3 as t
import worker_event_adapter as a

HERE = Path(__file__).resolve().parent
contract=json.loads(a.CONTRACT.read_text())
fixture_path=HERE.parent/"telemetry/runtime-events-example.fixture.jsonl"
original=[json.loads(l) for l in fixture_path.read_text().splitlines()]
NODES=["node-1","node-2","node-3","node-4"]
def normalized(rows=None,evidence_kind="fixture"):
    return a.normalize(copy.deepcopy(original if rows is None else rows),
                       run_id="fixture-not-runtime",expected_nodes=NODES,
                       evidence_kind=evidence_kind,contract=contract)

class NativeTargetEncoding(unittest.TestCase):
    def test_changed_timing_reducer_is_rejected(self):
        from unittest.mock import patch
        with patch.object(a, "REDUCER_SHA", "0"*64), self.assertRaisesRegex(a.InputError, "validator changed"):
            normalized()

    def test_native_33_byte_target_and_max_minus_one_ticket(self):
        self.assertTrue(t.valid_minimal_ticket("ff"*31+"fe","00"+"ff"*32))
    def test_equality_loses(self):
        self.assertFalse(t.valid_minimal_ticket("ff"*32,"00"+"ff"*32))
    def test_generic_fow1_all_winning_boundary_is_not_minimal(self):
        self.assertFalse(t.valid_minimal_ticket("ff"*32,"01"+"00"*32))
    def test_zero_target_cannot_win(self):
        self.assertFalse(t.valid_minimal_ticket("00"*32,"00"*33))
    def test_smallest_target_and_ticket(self):
        self.assertTrue(t.valid_minimal_ticket("00"*32,"00"*32+"01"))
    def test_no_signed_prefixed_whitespace_or_oversized_hex(self):
        for ticket,target in [("-1","80"),("0x1","80"),("01"," 80"),
                              ("01","1"*100000),("1"*65,"80"),("01","01"+"00"*32)]:
            with self.subTest(ticket=ticket[:20],target=target[:20]):
                self.assertFalse(t.valid_minimal_ticket(ticket,target))
    def test_legacy_compact_encoding_preserved(self):
        self.assertTrue(t.valid_minimal_ticket("01","80"))
    def test_full_reducer_accepts_native_representation_without_relaxing_cap(self):
        d=oldtests.fixture()
        for e in d["events"]:
            if e["kind"]=="natural_win":
                e["ticket_hex"]="ff"*31+"fe"
                e["target_hex"]="00"+"ff"*32
        r=t.analyze(d)
        self.assertEqual(r["natural_wins"]["complete_count"],4)
        for e in d["events"]:
            if e["kind"]=="natural_win":
                e["target_hex"]="01"+"00"*32
        r=t.analyze(d)
        self.assertIsNone(r["natural_wins"]["complete_count"])
        self.assertEqual(r["natural_wins"]["status"],"UNDETERMINED")

class WorkerCounterexamples(unittest.TestCase):
    def test_retry_and_incomplete_attempt_kept_distinct(self):
        d,r=normalized()
        self.assertEqual(r["worker_instances"],4)
        failures=[x for x in r["local_attempt_durations"] if x["outcome"] in {"error","incomplete"}]
        self.assertEqual(len(failures),2)
        self.assertTrue(all(x["native_accepted"] is False for x in r["local_attempt_durations"]))
        self.assertEqual(len([e for e in d["events"] if e["kind"]=="job_started"]),2)
        rate=t.analyze(d)["natural_wins"]
        self.assertIsNone(rate["complete_count"])
        self.assertIsNone(rate["observation_seconds"])
        self.assertIsNone(rate["rate_per_second"])
    def test_local_qualifying_ticket_does_not_create_native_win(self):
        rows=copy.deepcopy(original)
        for r in rows:
            if r["kind"]=="natural_trial_finished":
                r["details"]["qualifies"]=True
                r["details"]["ticket_hex"]="00"*32
        d,r=normalized(rows)
        self.assertTrue(r["observed_local_trials"][0]["local_qualifies"])
        self.assertFalse(any(e["kind"]=="natural_win" for e in d["events"]))
        self.assertIsNone(t.analyze(d)["natural_wins"]["complete_count"])
    def test_out_of_range_trial_target_rejected(self):
        rows=copy.deepcopy(original)
        next(r for r in rows if r["kind"]=="natural_trial_finished")["details"]["target_hex"]="ff"*33
        with self.assertRaises(a.InputError):
            normalized(rows)
    def test_trial_qualification_result_mismatch_rejected(self):
        rows=copy.deepcopy(original)
        d=next(r for r in rows if r["kind"]=="natural_trial_finished")["details"]
        d.update(ticket_hex="00"*32,target_hex="00"*32+"01",qualifies=False)
        with self.assertRaises(a.InputError):
            normalized(rows)
    def test_clock_domain_mismatch_is_unmeasured(self):
        rows=copy.deepcopy(original)
        next(r for r in rows if r["kind"]=="g14_finished")["monotonic_domain"]="another-process-domain"
        _,r=normalized(rows)
        value=next(x for x in r["local_attempt_durations"] if x["phase"]=="g14_replay")
        self.assertEqual(value["status"],"UNDETERMINED")
        self.assertIsNone(value["elapsed_ns"])
    def test_wrong_lease_end_is_unmeasured(self):
        rows=copy.deepcopy(original)
        next(r for r in rows if r["kind"]=="gate_c_finished")["lease_id"]="different-lease"
        _,r=normalized(rows)
        value=next(x for x in r["local_attempt_durations"] if x["phase"]=="gate_c_replay")
        self.assertEqual(value["status"],"UNDETERMINED")
    def test_changed_context_cannot_be_measured(self):
        for field in ["stream_id","network_id","execution_anchor","role_assignment"]:
            with self.subTest(field=field):
                rows=copy.deepcopy(original)
                next(r for r in rows if r["kind"]=="inference_finished")[field]="changed"
                _,r=normalized(rows)
                item=next(v for v in r["local_attempt_durations"] if v["phase"]=="inference" and v["attempt_id"]=="fixture-process-1:1")
                self.assertEqual(item["status"],"UNDETERMINED")
                self.assertIsNone(item["elapsed_ns"])
    def test_changed_session_provenance_rejected(self):
        for field,value in [("source_build_sha256","f"*64),("process_start_identity",{"changed":True}),
                            ("config_sha256","e"*64),("source_build_file_identity",{"inode":"other"})]:
            with self.subTest(field=field):
                rows=copy.deepcopy(original)
                next(r for r in rows if r["kind"]=="inference_finished")[field]=value
                with self.assertRaises(a.InputError):
                    normalized(rows)
    def test_phase_pair_splicing_cannot_borrow_another_job_attempt(self):
        rows=copy.deepcopy(original)
        for r in rows:
            if r["attempt_id"]=="fixture-process-1:1" and r["kind"] in {"inference_started","inference_finished"}:
                r.update(job_id="changed-job",offer_id="changed-job",lease_id="changed-lease",network_id="changed-network")
        _,report=normalized(rows)
        affected=[r for r in report["local_attempt_durations"] if r["attempt_id"]=="fixture-process-1:1"]
        self.assertEqual(len(affected),2)
        self.assertTrue(all(r["status"]=="UNDETERMINED" and r["elapsed_ns"] is None for r in affected))
    def test_runtime_identity_types_follow_contract(self):
        for field,value in [("job_id",[]),("lease_id",{}),("identity_complete",1),("role_epoch",2)]:
            with self.subTest(field=field):
                rows=copy.deepcopy(original)
                for r in rows:
                    if r["kind"] in {"inference_started","inference_finished"}:
                        r[field]=value
                with self.assertRaises(a.InputError):
                    normalized(rows)
    def test_common_clock_and_source_types_follow_contract(self):
        for field,value in [("monotonic_domain",[]),("boot_id",{}),("utc","2020-01-01 00:00:00Z"),
                            ("source_build_sha256",[]),("process_id",True),("evidence_refs",[])]:
            with self.subTest(field=field):
                rows=copy.deepcopy(original)
                for r in rows:
                    if r["observer_session_id"]=="fixture-process-1":
                        r[field]=value
                with self.assertRaises(a.InputError):
                    normalized(rows)
    def test_non_boolean_fixture_marker_cannot_enter_live_mode(self):
        for marker in [1,"true",None]:
            with self.subTest(marker=marker):
                rows=copy.deepcopy(original)
                for r in rows:
                    r.pop("_fixture")
                rows[0]["_fixture"]=marker
                with self.assertRaises(a.InputError):
                    normalized(rows,evidence_kind="live")
    def test_exact_duplicate_is_not_a_second_attempt(self):
        d,r=normalized(original+[copy.deepcopy(original[0])])
        self.assertEqual(r["duplicate_rows"],1)
        self.assertEqual(r["worker_instances"],4)
        self.assertEqual(len([e for e in d["events"] if e["kind"]=="job_started"]),2)
    def test_conflicting_duplicate_is_rejected(self):
        extra=copy.deepcopy(original[0]);extra["monotonic_ns"]="11"
        with self.assertRaises(a.InputError):
            normalized(original+[extra])
    def test_missing_end_is_not_complete(self):
        rows=[r for r in original if r["kind"]!="g14_finished"]
        _,r=normalized(rows)
        value=next(x for x in r["local_attempt_durations"] if x["phase"]=="g14_replay")
        self.assertEqual(value["status"],"UNDETERMINED")
    def test_fixture_cannot_be_live_evidence(self):
        with self.assertRaises(a.InputError):
            normalized(evidence_kind="live")
    def test_worker_cannot_self_assert_selected_acceptance(self):
        rows=copy.deepcopy(original)
        rows[0]["selected_state"]="selected"
        with self.assertRaises(a.InputError):
            normalized(rows)
    def test_large_sequence_gap_is_bounded_and_reported(self):
        rows=copy.deepcopy(original)
        rows[-1]["observation_seq"]="10000000000000000000000000000"
        _,r=normalized(rows)
        self.assertIn("SEQUENCE_GAP:fixture-process-1",r["issues"])
    def test_dropped_event_is_reported(self):
        rows=copy.deepcopy(original);rows[0]["dropped_before"]="1"
        _,r=normalized(rows)
        self.assertIn("DROPPED_EVENTS:fixture-process-1",r["issues"])
    def test_partial_file_is_rejected(self):
        with tempfile.TemporaryDirectory(prefix="synthetic-partial-") as tmp:
            p=Path(tmp)/"events.jsonl";p.write_text(json.dumps(original[0]))
            with self.assertRaises(a.InputError):
                a.load_records([p])


if __name__ == "__main__":
    unittest.main()
