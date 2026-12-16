#!/usr/bin/env python3
"""Synthetic, offline semantic tests. Passing tests are not four-node operation evidence."""
import copy
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import unittest
import timing_analysis_v3 as t
import tempfile

NODES = ["node0", "node1", "node2", "node3"]
DOMAIN = "one-persistent-observer/boot-A"
CHECKPOINT = "synthetic-final-selected-checkpoint"
ORIGIN = 1_700_000_000_000
UTC0 = datetime(2026, 12, 10, tzinfo=timezone.utc)


def make_event(kind, key, seconds, cycle=None, job=None, node="node0", seq=1):
    generation = "g0" if cycle is not None and cycle < 2 else "g1" if cycle is not None else None
    e = t.empty_event("synthetic-normal", node, key, kind, seq)
    e.update(job_id=job, cycle=cycle, lease_id=("lease-" + generation) if generation else None,
             generation=generation, stream_id="miner" if cycle is not None else None,
             utc=(UTC0 + timedelta(seconds=seconds)).isoformat(),
             monotonic_ns=round(seconds*t.NS), monotonic_domain=DOMAIN,
             native_ms=ORIGIN+round(seconds*1000), timestamp_basis="occurrence",
             scheduled_monotonic_ns=cycle*600*t.NS if cycle is not None else None,
             scheduled_native_ms=ORIGIN+cycle*600000 if cycle is not None else None,
             selected_state="selected", selection_checkpoint=CHECKPOINT, api_status="available")
    return e


def four(document, event):
    for node in NODES:
        document["events"].append(dict(event, node_id=node, native_receipt_verified=True))


def fixture():
    d = dict(schema=t.SCHEMA, run_id="synthetic-normal", evidence_kind="fixture",
             experiment_started=True, expected_nodes=NODES.copy(), selection_checkpoint=CHECKPOINT,
             source={"description": "synthetic timing facts; no node or protocol execution"},
             window={"closed": True, "clock_continuity_verified": True, "monotonic_domain": DOMAIN,
                     "start_monotonic_ns": 0, "end_monotonic_ns": 2400*t.NS,
                     "start_utc": UTC0.isoformat(), "end_utc": (UTC0+timedelta(seconds=2400)).isoformat(),
                     "native_start_ms": ORIGIN, "native_end_ms": ORIGIN+2400000,
                     "coverage_by_node": {n: True for n in NODES}},
             schedule=[], handover_plans=[], events=[])
    for cycle in range(4):
        gen = "g0" if cycle < 2 else "g1"
        d["schedule"].append(dict(stream_id="miner", cycle=cycle, lease_id="lease-"+gen, generation=gen,
                                  monotonic_domain=DOMAIN, scheduled_monotonic_ns=cycle*600*t.NS,
                                  scheduled_native_ms=ORIGIN+cycle*600000))
        job = "job"+str(cycle)
        for kind, offset in [("job_started", 0), ("tb1_published", 1),
                             ("inference_started", 2), ("inference_finished", 12)]:
            d["events"].append(make_event(kind, job+"/"+kind, cycle*600+offset, cycle, job))
        if cycle > 0:
            for kind, offset in [("g14_started", 30), ("g14_finished", 80),
                                 ("gate_c_started", 31), ("gate_c_finished", 101)]:
                d["events"].append(make_event(kind, job+"/"+kind, cycle*600+offset, cycle, job))
    # A second distinct job in one cycle is valid. It is not another cadence opportunity.
    for kind, offset in [("job_started", 0), ("tb1_published", 1),
                         ("inference_started", 3), ("inference_finished", 15),
                         ("g14_started", 40), ("g14_finished", 95),
                         ("gate_c_started", 42), ("gate_c_finished", 102)]:
        d["events"].append(make_event(kind, "job1b/"+kind, 600+offset, 1, "job1b", node="node2"))
    for cycle, job, suffix, at in [(1,"job1","a",620),(1,"job1b","b",625),
                                    (2,"job2","c",1220),(3,"job3","d",1820)]:
        e = make_event("natural_win", "win/"+suffix, at, cycle, job)
        e.update(claim_id="claim-"+suffix, ticket_hex="01", target_hex="80", in_window=True,
                 native_block="block-"+suffix)
        four(d,e)
    for job, cycle, at in [("job1",1,1100),("job2",2,2301)]:
        e = make_event("final_accepted", "final/"+job, at, cycle, job)
        e.update(claim_id={"job1":"claim-a","job2":"claim-c"}[job], native_block="block-final-"+job)
        four(d,e)
    d["handover_plans"] = [dict(stream_id="miner", from_generation="g0", to_generation="g1",
                                boundary_cycle=2, scheduled_native_ms=ORIGIN+1200000,
                                scheduled_monotonic_ns=1200*t.NS, monotonic_domain=DOMAIN)]
    four(d, make_event("handover_certified", "handover/g1", 1190, 2))
    return d


def remove(d, predicate):
    d["events"] = [e for e in d["events"] if not predicate(e)]


def scenario(name):
    d=fixture()
    if name == "normal":
        return d
    if name == "native_accelerated_actual_late":
        d["window"]["native_end_ms"] = ORIGIN+240000000
        for e in d["events"]:
            if e["kind"] == "job_started" and e["cycle"] == 2:
                e["monotonic_ns"] += t.NS
        return d
    if name == "registration_only":
        for e in d["events"]:
            if e["kind"] == "job_started":
                e["kind"] = "job_registered"; e["timestamp_basis"]="registration"
        return d
    if name == "reorg_removed":
        for e in list(d["events"]):
            if e["kind"] == "natural_win" and e["claim_id"] == "claim-a":
                d["events"].append(dict(e, observation_seq=2, selected_state="removed"))
        return d
    if name == "reorg_disagreement":
        e=next(e for e in d["events"] if e["kind"]=="natural_win" and e["node_id"]=="node0")
        d["events"].append(dict(e,observation_seq=2,selected_state="removed"))
        return d
    if name == "api_unsupported":
        e=make_event("api_status","api/node0",10)
        e.update(api_status="unsupported",selected_state="unknown",missing_data=["unknown view"])
        d["events"].append(e)
        return d
    if name == "observation_gap":
        d["events"].append(make_event("observation_gap","gap/node1",750,node="node1"))
        d["window"]["coverage_by_node"]["node1"]=False
        return d
    if name == "restart_clock_reset":
        d["events"].append(make_event("node_restart","restart/node0",1195))
        for e in d["events"]:
            if e["kind"]=="job_started" and e["cycle"]>=2:
                e["monotonic_domain"]="worker-after-restart/boot-B"
                e["monotonic_ns"]-=1200*t.NS
        return d
    if name == "restart_resume_original":
        d["events"].append(make_event("node_restart","restart/node0",1195))
        e=make_event("job_resumed","resume/job1",1210,1,"job1")
        e["resumes_event_key"]="job1/job_started"
        d["events"].append(e)
        return d
    if name == "restart_duplicate_start":
        d["events"].append(make_event("node_restart","restart/node0",1195))
        d["events"].append(make_event("job_started","restarted/job1/start",1210,1,"job1"))
        return d
    if name == "old_generation_new_start":
        for e in d["events"]:
            if e["kind"]=="job_started" and e["cycle"]==2:
                e["generation"]="g0"; e["lease_id"]="lease-g0"
        return d
    if name == "missing_cycle":
        remove(d, lambda e:e["kind"]=="job_started" and e["cycle"]==2)
        return d
    if name == "bounded_boundary":
        for e in d["events"]:
            if e["kind"]=="job_started" and e["cycle"]==2:
                e.update(timestamp_basis="bounded_occurrence",monotonic_ns=None,
                         monotonic_lower_ns=1199*t.NS,monotonic_upper_ns=1201*t.NS)
        return d
    if name == "target_equality":
        for e in d["events"]:
            if e["kind"]=="natural_win" and e["claim_id"]=="claim-a":
                e["ticket_hex"]=e["target_hex"]
        return d
    raise ValueError(name)


SCENARIOS = ["normal","native_accelerated_actual_late","registration_only","reorg_removed",
             "reorg_disagreement","api_unsupported","observation_gap","restart_clock_reset",
             "restart_resume_original","restart_duplicate_start","old_generation_new_start",
             "missing_cycle","bounded_boundary","target_equality"]


class TimingTests(unittest.TestCase):
    def test_normal_cadence_real_inference_both_replays_and_network_rate(self):
        r=t.analyze(fixture())
        self.assertEqual(r["cadence"]["status"],"NO_OBSERVED_INTERVAL_OVER_600_SECONDS")
        self.assertEqual([x["seconds"] for x in r["cadence"]["intervals"]],[600,600,600])
        self.assertEqual(r["natural_wins"]["complete_count"],4)
        self.assertEqual(r["natural_wins"]["rate_per_second"],1/600)
        self.assertEqual(r["natural_wins"]["estimated_mean_seconds_per_win"],600)
        self.assertEqual([x["selected_win_count"] for x in r["natural_wins"]["per_cycle"]],[0,2,1,1])
        job=next(x for x in r["stage_durations"] if x["job_id"]=="job1")
        self.assertEqual(job["inference"]["seconds"],10)
        self.assertEqual(job["g14_replay"]["seconds"],50)
        self.assertEqual(job["gate_c_replay"]["seconds"],70)
        self.assertEqual(r["generation_handovers"][0]["status"],"OBSERVED")
        self.assertEqual(r["evidence_scope"],"SYNTHETIC_FIXTURE_ONLY")
        self.assertEqual(r["natural_wins"]["long_term_target_attainment"],"NOT_DEMONSTRATED")

    def test_final_gap_over_600_does_not_fail_cadence(self):
        r=t.analyze(fixture())
        self.assertEqual(r["final_intervals"]["exact_summary_seconds"]["max"],1201)
        self.assertFalse(r["final_intervals"]["maximum_600_seconds_requirement"])
        self.assertEqual(r["cadence"]["status"],"NO_OBSERVED_INTERVAL_OVER_600_SECONDS")

    def test_accelerated_native_clock_never_replaces_actual_time(self):
        r=t.analyze(scenario("native_accelerated_actual_late"))
        self.assertEqual(r["window"]["native_to_monotonic_ratio_diagnostic"],100)
        self.assertEqual(r["cadence"]["intervals"][1]["native_seconds_diagnostic"],600)
        self.assertEqual(r["cadence"]["intervals"][1]["seconds"],601)
        self.assertEqual(r["cadence"]["status"],"OBSERVED_INTERVAL_OVER_600_SECONDS")
        self.assertIsNone(r["cadence"]["adopted_jitter_tolerance_seconds"])
        self.assertEqual(r["cadence"]["cycle_rows"][2]["planned_delay"]["seconds"],1)

    def test_registration_and_schedule_never_fabricate_actual_starts(self):
        r=t.analyze(scenario("registration_only"))
        self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
        self.assertEqual(r["cadence"]["intervals"],[])
        self.assertEqual(r["natural_wins"]["complete_count"],4,"rate is independent of unavailable start measurement")

    def test_early_start_is_a_negative_schedule_delay(self):
        d=fixture()
        for e in d["events"]:
            if e["kind"]=="job_started" and e["cycle"]==2:e["monotonic_ns"]-=t.NS
        r=t.analyze(d)
        self.assertEqual(r["cadence"]["cycle_rows"][2]["planned_delay"]["seconds"],-1)

    def test_reorg_removed_records_reduce_selected_count_and_not_time(self):
        r=t.analyze(scenario("reorg_removed"))
        self.assertEqual(r["natural_wins"]["complete_count"],3)
        self.assertEqual(r["natural_wins"]["observation_seconds"],2400)
        self.assertEqual(r["natural_wins"]["rate_per_second"],3/2400)
        self.assertEqual(len(r["excluded_events"]),1)

    def test_reorg_disagreement_cannot_be_reported_as_complete_rate(self):
        r=t.analyze(scenario("reorg_disagreement"))
        self.assertIsNone(r["natural_wins"]["complete_count"])
        self.assertIsNone(r["natural_wins"]["rate_per_second"])

    def test_four_node_copies_retransmission_and_aliases_do_not_inflate_wins(self):
        d=fixture()
        copies=[copy.deepcopy(e) for e in d["events"] if e["event_key"]=="win/a"]
        d["events"] += copies
        d["events"] += [dict(e,event_key="same-claim-another-observation") for e in copies]
        r=t.analyze(d)
        self.assertEqual(r["natural_wins"]["complete_count"],4)

    def test_unsupported_api_and_missing_observation_are_undetermined(self):
        for name in ["api_unsupported","observation_gap"]:
            with self.subTest(name=name):
                r=t.analyze(scenario(name))
                self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
                self.assertEqual(r["natural_wins"]["status"],"UNDETERMINED")
                self.assertIsNone(r["natural_wins"]["rate_per_second"])

    def test_restart_different_monotonic_domains_are_not_subtracted(self):
        r=t.analyze(scenario("restart_clock_reset"))
        self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
        self.assertIsNone(r["cadence"]["intervals"][1]["seconds"])
        self.assertEqual(len(r["restarts"]),1)

    def test_original_job_resume_is_not_a_new_start_or_obsolete_work(self):
        r=t.analyze(scenario("restart_resume_original"))
        self.assertFalse(r["cadence"]["duplicate_job_starts"])
        self.assertEqual(len(r["resumptions"]),1)
        self.assertIn("resume/job1",r["generation_handovers"][0]["continuing_original_obligations"])
        self.assertEqual(r["cadence"]["status"],"NO_OBSERVED_INTERVAL_OVER_600_SECONDS")

    def test_restart_duplicate_old_generation_new_start_and_missing_cycle(self):
        r=t.analyze(scenario("restart_duplicate_start"))
        self.assertIn("job1",r["cadence"]["duplicate_job_starts"])
        r=t.analyze(scenario("old_generation_new_start"))
        self.assertTrue(r["generation_handovers"][0]["unexpected_old_generation_starts"])
        self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
        r=t.analyze(scenario("missing_cycle"))
        self.assertEqual(r["cadence"]["missing_cycles"][0]["cycle"],2)
        self.assertEqual(r["cadence"]["intervals"][1]["cycle_step"],2)

    def test_bounded_event_crossing_600_does_not_gain_a_jitter_allowance(self):
        r=t.analyze(scenario("bounded_boundary"))
        self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
        self.assertEqual(r["cadence"]["intervals"][1]["lower_seconds"],599)
        self.assertEqual(r["cadence"]["intervals"][1]["upper_seconds"],601)
        self.assertTrue(r["cadence"]["successive_starts_observed"])
        self.assertEqual(r["generation_handovers"][0]["status"], "OBSERVED")

    def test_nonpositive_or_overlapping_start_order_is_not_continuity(self):
        for seconds in (599, 600):
            d=fixture()
            for e in d["events"]:
                if e["kind"]=="job_started" and e["cycle"]==2:
                    e["monotonic_ns"]=seconds*t.NS
            r=t.analyze(d)
            self.assertFalse(r["cadence"]["successive_starts_observed"])
            self.assertEqual(r["generation_handovers"][0]["status"], "UNDETERMINED")

    def test_target_equality_is_not_a_natural_winner(self):
        r=t.analyze(scenario("target_equality"))
        self.assertEqual(r["natural_wins"]["observed_selected_unique_count"],3)
        self.assertIsNone(r["natural_wins"]["rate_per_second"])
        self.assertTrue(r["natural_wins"]["invalid_win_events"])

    def test_no_wins_complete_window_is_zero_rate_not_zero_mean_interval(self):
        d=fixture(); remove(d,lambda e:e["kind"]=="natural_win")
        r=t.analyze(d)
        self.assertEqual(r["natural_wins"]["complete_count"],0)
        self.assertEqual(r["natural_wins"]["rate_per_second"],0)
        self.assertIsNone(r["natural_wins"]["estimated_mean_seconds_per_win"])
        self.assertEqual(r["natural_wins"]["observation_seconds"],2400)

    def test_missing_node_receipt_cannot_turn_partial_count_into_network_count(self):
        d=fixture(); remove(d,lambda e:e["kind"]=="natural_win" and e["node_id"]=="node3")
        r=t.analyze(d)
        self.assertIsNone(r["natural_wins"]["complete_count"])

    def test_mixed_runs_and_conflicting_clock_evidence_are_rejected(self):
        d=fixture();d["events"][0]["run_id"]="wrong"
        with self.assertRaises(t.InputError):t.analyze(d)
        d=fixture();first=next(e for e in d["events"] if e["kind"]=="natural_win")
        d["events"].append(dict(first,observation_seq=2,monotonic_ns=first["monotonic_ns"]+1))
        r=t.analyze(d)
        self.assertIsNone(r["natural_wins"]["rate_per_second"])

    def test_final_from_another_claim_cannot_complete_job_duration(self):
        d=fixture()
        for e in d["events"]:
            if e["kind"]=="final_accepted" and e["job_id"]=="job1":
                e["claim_id"]="unrelated-claim"
        r=t.analyze(d)
        job=next(x for x in r["stage_durations"] if x["job_id"]=="job1")
        self.assertEqual(job["start_to_final"]["status"],"UNDETERMINED")
        self.assertIn("final/job1",r["stage_source_linkage_issues"])
        self.assertEqual(r["natural_wins"]["complete_count"],4)

    def test_review_handover_requires_exact_boundary_no_duplicate_and_certificate_time(self):
        for name in ["missing_cycle", "restart_duplicate_start"]:
            with self.subTest(name=name):
                r=t.analyze(scenario(name))
                self.assertEqual(r["generation_handovers"][0]["status"],"UNDETERMINED")
                self.assertTrue(r["generation_handovers"][0]["measurement_issues"])
        d=fixture()
        for e in d["events"]:
            if e["kind"]=="handover_certified":
                e.update(native_ms=None,monotonic_ns=None,timestamp_basis="unavailable")
        r=t.analyze(d)
        self.assertEqual(r["generation_handovers"][0]["status"],"UNDETERMINED")
        self.assertFalse(r["generation_handovers"][0]["certificate_order_known"])

    def test_review_latest_reorg_removal_cannot_be_evaded_by_claim_alias(self):
        d=fixture()
        d["events"] += [dict(e,event_key="same-claim-another-observation")
                        for e in list(d["events"]) if e["event_key"]=="win/a"]
        d["events"] += [dict(e,observation_seq=2,selected_state="removed")
                        for e in list(d["events"]) if e["event_key"]=="win/a"]
        r=t.analyze(d)
        self.assertEqual(r["natural_wins"]["complete_count"],3)
        self.assertEqual(r["natural_wins"]["rate_per_second"],3/2400)
        self.assertEqual(r["natural_wins"]["observation_seconds"],2400)
        self.assertEqual(sum(x.get("claim_id")=="claim-a" for x in r["excluded_events"]),1)

    def test_review_replay_endpoints_bind_original_job_contract(self):
        for field,value in [("generation","different-generation"),("lease_id","different-lease"),("cycle",5)]:
            with self.subTest(field=field):
                d=fixture()
                for e in d["events"]:
                    if e["kind"]=="g14_finished" and e["job_id"]=="job1":e[field]=value
                r=t.analyze(d)
                job=next(x for x in r["stage_durations"] if x["job_id"]=="job1")
                self.assertEqual(job["g14_replay"]["status"],"UNDETERMINED")
                self.assertIsNone(job["g14_replay"]["seconds"])
                self.assertTrue(r["stage_contract_issues"])
                self.assertEqual(job["gate_c_replay"]["seconds"],70)

    def test_existing_live_probe_remains_unstarted_and_undetermined(self):
        probe = dict(schema="palw-600s-current-runtime-observer-probe-v1", readOnly=True,
                     nodes=[dict(port=38120+i, residentStateError=dict(message="unknown view")) for i in range(4)])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "probe.json"
            path.write_text(json.dumps(probe))
            before = t.sha256(path)
            d = t.import_probe(path)
            self.assertEqual(t.sha256(path), before)
        r = t.analyze(d)
        self.assertFalse(r["experiment_started"])
        self.assertEqual(r["evidence_kind"],"live")
        self.assertEqual(len(d["events"]),4)
        self.assertTrue(all(e["api_status"]=="unsupported" for e in d["events"]))
        self.assertEqual(r["cadence"]["status"],"UNDETERMINED")
        self.assertIsNone(r["natural_wins"]["complete_count"])
        self.assertIsNone(r["natural_wins"]["observation_seconds"])
        self.assertIsNone(r["natural_wins"]["rate_per_second"])
        self.assertFalse(any(e["kind"]=="job_started" for e in d["events"]))


if __name__ == "__main__":
    unittest.main()
