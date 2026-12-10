#!/usr/bin/env python3
"""Normalize public worker occurrence events; never manufacture native acceptance."""
from __future__ import annotations
import argparse
from collections import defaultdict
from datetime import datetime, timezone
import hashlib, json, re, runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
CONTRACT = HERE.parent / "telemetry/runtime-events-contract-v2.json"
REDUCER = HERE / "timing_analysis_v3.py"
REDUCER_SHA = "7507bafe8798b00cbcb8faba6bfdb837b41fe5f96a45aaca76c3e6b77083ae51"
CONTRACT_SHA = "a5b8a5d3d0d1601cd3356c9d7e4e5d4ace994f1df4c8fc455504a460fa22872a"
MAX_BYTES = 256 << 20
MAX_RECORDS = 100000
MAX_ROW = 32768
PHASES = {
    "job_worker": ("job_started", "job_finished"),
    "inference": ("inference_started", "inference_finished"),
    "g14_replay": ("g14_started", "g14_finished"),
    "gate_c_replay": ("gate_c_started", "gate_c_finished"),
}
CONTEXT = ("job_id", "native_job_id", "offer_id", "lease_id", "generation",
           "cycle", "profile_id", "registration_id", "work_key",
           "canonical_attempt", "allocation_id", "role", "stream_id", "network_id",
           "execution_anchor", "role_epoch", "role_assignment")
SESSION_CONTEXT = ("process_id", "process_start_identity", "source_build_sha256",
                   "source_build_file_identity", "source_build_basis", "config_sha256",
                   "source_commit", "source_commit_basis", "evidence_refs")

class InputError(ValueError):
    pass

def require(ok, why):
    if not ok:
        raise InputError(why)

def sha(path):
    with Path(path).open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

def decimal(value, name, nullable=False):
    if nullable and value is None:
        return None
    require(isinstance(value,str) and re.fullmatch(r"0|[1-9][0-9]{0,38}",value),
            "noncanonical decimal string: " + name)
    return int(value)

def canonical(value):
    return json.dumps(value,sort_keys=True,ensure_ascii=False,separators=(",",":"))

def load_records(paths):
    rows, refs, total = [], [], 0
    for path in paths:
        path = Path(path).resolve()
        require(path.is_file(), "not a regular input")
        before = path.stat()
        total += before.st_size
        require(total <= MAX_BYTES, "bounded batch bytes exceeded; split by complete session")
        digest = sha(path)
        with path.open("rb") as f:
            for line_number, line in enumerate(f,1):
                require(len(line) <= MAX_ROW, "row exceeds emitter bound")
                require(line.endswith(b"\n"), "partial final row; observation incomplete")
                require(bool(line.strip()), "empty JSONL row")
                row = json.loads(line)
                require(isinstance(row,dict), "record must be an object")
                rows.append(row)
                require(len(rows) <= MAX_RECORDS, "bounded record batch exceeded")
        after = path.stat()
        require((before.st_dev,before.st_ino,before.st_size,before.st_mtime_ns) ==
                (after.st_dev,after.st_ino,after.st_size,after.st_mtime_ns)
                and sha(path)==digest, "input changed while captured; use stable bounded copy")
        refs.append({"path":str(path),"sha256":digest,"bytes":after.st_size})
    return rows, refs

def normalize(rows, *, run_id, expected_nodes, evidence_kind, contract):
    require(evidence_kind in {"live","fixture"}, "explicit evidence kind required")
    require(len(expected_nodes)==4 and len(set(expected_nodes))==4,
            "exact four expected nodes required")
    require(len(rows)<=MAX_RECORDS, "too many records")
    common=set(contract["required_common"])
    worker=set(contract["required_worker"])
    worker_kinds=set(contract["worker_kinds"])
    unique, sessions, workers, issues = {}, defaultdict(list), [], []
    auxiliaries, duplicate_count = [], 0
    for row in rows:
        require(row.get("schema")=="palw-runtime-events-v1","wrong worker schema")
        require("_fixture" not in row or type(row["_fixture"]) is bool,
                "fixture marker must be an exact boolean")
        require(not (evidence_kind=="live" and row.get("_fixture") is True),
                "synthetic record cannot be live evidence")
        require(evidence_kind!="fixture" or row.get("_fixture") is True,
                "fixture records must carry _fixture=true")
        if row.get("kind")=="telemetry_stopped":
            issues.append("TELEMETRY_STOPPED:"+str(row.get("observer_session_id")))
            auxiliaries.append(row)
            continue
        require(common <= row.keys(),"required common fields missing")
        require(row["run_id"]==run_id,"mixed run IDs")
        require(row["node_id"] in expected_nodes,"node outside run")
        require(isinstance(row["observer_session_id"],str) and row["observer_session_id"],
                "session identity required")
        require(row["experiment_window_authority"] is False
                and row["native_ms"] is None
                and row["native_acceptance_block"] is None
                and row["selected_state"] is None,
                "worker-only record claims experiment or native authority")
        for field in ("boot_id","monotonic_domain","utc","source_commit"):
            value=row[field]
            require(value is None or (isinstance(value,str) and 0<len(value)<=1024),
                    "invalid nullable common string: "+field)
        for field in ("source_build_sha256","config_sha256"):
            require(isinstance(row[field],str) and re.fullmatch("[0-9a-f]{64}",row[field]),
                    "invalid public source digest: "+field)
        require(type(row["process_id"]) is int and 0<row["process_id"]<2**32,
                "invalid process ID")
        require(isinstance(row["process_start_identity"],dict)
                and row["process_start_identity"].get("process_instance")==row["observer_session_id"]
                and row["process_start_identity"].get("pid")==row["process_id"],
                "process identity does not bind this session")
        require(isinstance(row["source_build_file_identity"],dict)
                and isinstance(row["evidence_refs"],dict),"public provenance objects required")
        for field in ("source_build_basis","source_commit_basis"):
            require(isinstance(row[field],str) and 0<len(row[field])<=1024,
                    "public source basis must be a bounded string")
        if row["utc"] is not None:
            require(re.match(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T",row["utc"])
                    and re.search(r"(?:Z|\+00:00)$",row["utc"]),"UTC occurrence format invalid")
            try:
                stamp=datetime.fromisoformat(row["utc"].replace("Z","+00:00"))
            except ValueError as error:
                raise InputError("invalid UTC occurrence") from error
            require(stamp.tzinfo is not None and stamp.utcoffset().total_seconds()==0,
                    "UTC occurrence requires zero offset")
        seq=decimal(row["observation_seq"],"observation_seq")
        decimal(row["monotonic_ns"],"monotonic_ns",nullable=True)
        decimal(row["utc_unix_ns"],"utc_unix_ns",nullable=True)
        dropped=decimal(row["dropped_before"],"dropped_before")
        if dropped:
            issues.append("DROPPED_EVENTS:"+row["observer_session_id"])
        key=row["event_key"]
        require(isinstance(key,str) and key,"event key required")
        if key in unique:
            require(canonical(row)==canonical(unique[key]),"conflicting duplicate event")
            duplicate_count+=1
            continue
        unique[key]=row
        sessions[(row["node_id"],row["observer_session_id"])].append(row)
        if row["kind"]=="telemetry_session_started":
            auxiliaries.append(row)
            continue
        require(row["kind"] in worker_kinds and worker <= row.keys(),
                "unknown kind or required worker fields missing")
        require(row["timestamp_basis"] in {"occurrence","unavailable"},
                "worker time is not an occurrence")
        require(isinstance(row["attempt_id"],str) and row["attempt_id"],
                "worker instance identity required")
        require(type(row["identity_complete"]) is bool,"identity completeness must be boolean")
        for field in ("job_id","native_job_id","offer_id","lease_id","stream_id","profile_id",
                      "network_id","registration_id","role_assignment","generation",
                      "execution_anchor","work_key","canonical_attempt","claim_id","allocation_id"):
            value=row[field]
            require(value is None or (isinstance(value,str) and 0<len(value)<=512),
                    "invalid nullable identity string: "+field)
        require(isinstance(row["role"],str) and 0<len(row["role"])<=128,"role must be a string")
        require(isinstance(row["source_callsite"],str) and 0<len(row["source_callsite"])<=1024,
                "callsite must be a bounded string")
        require(row["job_id"] is None or row["offer_id"] is None or row["job_id"]==row["offer_id"],
                "job/offer observation identity differs")
        for field in ("cycle","role_epoch","scheduled_native_ms","offer_accepted_native_ms"):
            decimal(row[field],field,nullable=True)
        require(isinstance(row["details"],dict),"details object required")
        workers.append(row)
    for (node,session),group in sessions.items():
        for field in SESSION_CONTEXT:
            require(all(field in r for r in group), "session provenance field missing: "+field)
            require(all(r[field]==group[0][field] for r in group),
                    "session provenance changed: "+field)
        seqs=sorted(decimal(r["observation_seq"],"observation_seq") for r in group)
        require(len(seqs)==len(set(seqs)),"conflicting per-session sequence")
        if not any(r["kind"]=="telemetry_session_started" for r in group):
            issues.append("SESSION_HEADER_MISSING:"+session)
        if seqs and (seqs[0] != 1 or any(b != a + 1 for a,b in zip(seqs,seqs[1:]))):
            issues.append("SEQUENCE_GAP:"+session)
        if any(not r["boot_id"] or not r["monotonic_domain"] for r in group):
            issues.append("CLOCK_DOMAIN_INCOMPLETE:"+session)
    attempts=defaultdict(list)
    for r in workers:
        attempts[(r["node_id"],r["observer_session_id"],r["attempt_id"])].append(r)
    durations=[]
    for key,group in sorted(attempts.items()):
        attempt_conflicts=[field for field in CONTEXT if any(r[field]!=group[0][field] for r in group)]
        known_claims={r["claim_id"] for r in group if r["claim_id"] is not None}
        if len(known_claims)>1:
            attempt_conflicts.append("claim_id")
        if attempt_conflicts:
            issues.append("ATTEMPT_IDENTITY_CONFLICT:"+key[2])
        for phase,(begin,end) in PHASES.items():
            starts=[r for r in group if r["kind"]==begin]
            ends=[r for r in group if r["kind"]==end]
            if not starts and not ends:
                continue
            item={"node_id":key[0],"session_id":key[1],"attempt_id":key[2],
                  "phase":phase,"elapsed_ns":None,"elapsed_seconds":None,
                  "status":"UNDETERMINED","outcome":None,
                  "native_accepted":False,"scope":"local numerical attempt only"}
            if attempt_conflicts:
                item["reason"]="identity changed within worker attempt"
                item["scope_conflicts"]=attempt_conflicts
            elif len(starts)!=1 or len(ends)!=1:
                item["reason"]="missing or multiple attempt endpoints"
            else:
                a,b=starts[0],ends[0]
                item["job_id"]=a["job_id"]
                item["outcome"]=b["details"].get("outcome")
                different=[k for k in CONTEXT if a[k]!=b[k]]
                if a["claim_id"] is not None and b["claim_id"] is not None and a["claim_id"]!=b["claim_id"]:
                    different.append("claim_id")
                first=decimal(a["monotonic_ns"],"monotonic_ns",nullable=True)
                last=decimal(b["monotonic_ns"],"monotonic_ns",nullable=True)
                if different:
                    item["reason"]="identity changed: "+",".join(different)
                elif not a["boot_id"] or a["boot_id"]!=b["boot_id"] or not a["monotonic_domain"] or a["monotonic_domain"]!=b["monotonic_domain"]:
                    item["reason"]="clock domains cannot be subtracted"
                elif a["timestamp_basis"]!="occurrence" or b["timestamp_basis"]!="occurrence" or first is None or last is None or last<first:
                    item["reason"]="actual ordered endpoints unavailable"
                else:
                    ns=last-first
                    item.update(status="MEASURED_LOCAL_ATTEMPT",elapsed_ns=ns,
                                elapsed_seconds=ns/1_000_000_000)
                if a["identity_complete"] is not True or b["identity_complete"] is not True:
                    item["identity_complete"]=False
                    item["native_binding_required"]=True
            durations.append(item)
    events, trials = [], []
    require(sha(REDUCER)==REDUCER_SHA,"fixed target validator changed")
    target_validator=runpy.run_path(str(REDUCER),run_name="minimal_target_validator_import")["valid_minimal_ticket"]
    skipped_v2 = []
    for r in workers:
        if r["kind"]=="job_finished":
            skipped_v2.append(r["event_key"])
            continue
        kind="trial_completed" if r["kind"]=="natural_trial_finished" else r["kind"]
        missing=["NATIVE_SELECTED_CHECKPOINT_BINDING_REQUIRED"]
        if r["identity_complete"] is not True:
            missing.append("WORKER_IDENTITY_INCOMPLETE")
        event={
            "run_id":run_id,"node_id":r["node_id"],"kind":kind,
            "event_key":r["event_key"],"observation_seq":decimal(r["observation_seq"],"observation_seq"),
            "job_id":r["job_id"],"cycle":decimal(r["cycle"],"cycle",nullable=True),
            "lease_id":r["lease_id"],"generation":r["generation"],"stream_id":r["stream_id"],
            "utc":r["utc"],"monotonic_ns":decimal(r["monotonic_ns"],"monotonic_ns",nullable=True),
            "monotonic_domain":r["monotonic_domain"],"native_ms":None,
            "scheduled_monotonic_ns":None,
            "scheduled_native_ms":decimal(r["scheduled_native_ms"],"scheduled_native_ms",nullable=True),
            "timestamp_basis":r["timestamp_basis"],"selected_state":"unknown",
            "selection_checkpoint":None,"api_status":"available","missing_data":missing,
            "native_receipt_verified":False,"native_block":None,"profile_id":r["profile_id"],
            "claim_id":r["claim_id"],"attempt_id":r["attempt_id"],
            "worker_outcome":r["details"].get("outcome"),
            "native_job_id":r["native_job_id"],"source_callsite":r["source_callsite"],
            "worker_binary_sha256":r["source_build_sha256"],
            "identity_semantics":"job_id is the accepted-offer identity; occurrence is numerical worker entry"
        }
        if kind=="trial_completed":
            d=r["details"]
            require(isinstance(d.get("ticket_hex"),str) and re.fullmatch("[0-9a-f]{64}",d["ticket_hex"]),
                    "expected exact 32-byte public Ticket")
            require(isinstance(d.get("target_hex"),str) and re.fullmatch("[0-9a-f]{66}",d["target_hex"]),
                    "expected exact 33-byte public target")
            require(type(d.get("qualifies")) is bool,"explicit local qualification result required")
            require(target_validator("0",d["target_hex"]),
                    "local trial target is not a positive target below the Minimal bound")
            require(target_validator(d["ticket_hex"],d["target_hex"])==d["qualifies"],
                    "local qualification result contradicts the exact public Ticket and target")
            trials.append({"event_key":r["event_key"],"attempt_id":r["attempt_id"],
                           "ticket_hex":d["ticket_hex"],"target_hex":d["target_hex"],
                           "local_qualifies":d["qualifies"],"native_accepted":False})
            event.update(ticket_hex=d["ticket_hex"],target_hex=d["target_hex"],
                         local_qualifies=d["qualifies"],in_window=None)
        events.append(event)
    document={
        "schema":"palw-600s-observations-v1","run_id":run_id,"evidence_kind":evidence_kind,
        "experiment_started":False,"expected_nodes":expected_nodes,"selection_checkpoint":None,
        "window":{"closed":False,"clock_continuity_verified":False,"monotonic_domain":None,
                  "start_monotonic_ns":None,"end_monotonic_ns":None,"start_utc":None,"end_utc":None,
                  "native_start_ms":None,"native_end_ms":None,
                  "coverage_by_node":{n:False for n in expected_nodes}},
        "schedule":[],"handover_plans":[],"events":events
    }
    diagnostic={
        "schema":"palw-worker-occurrence-diagnostic-v1","evidence_kind":evidence_kind,
        "run_id":run_id,"status":"LOCAL_OCCURRENCES_ONLY_NATIVE_BINDING_REQUIRED",
        "input_rows":len(rows),"deduplicated_rows":len(unique),
        "duplicate_rows":duplicate_count,"worker_instances":len(attempts),
        "issues":sorted(set(issues)),"local_attempt_durations":durations,
        "observed_local_trials":trials,"observed_local_trial_count":len(trials),
        "experiment_started":False,"natural_win_count":None,"experiment_seconds":None,
        "natural_win_rate":None,"all_goal_pass":False,
        "job_finished_events_kept_in_diagnostic_only":skipped_v2,
        "limits":[
            "Worker records do not authenticate a selected Original, Final, lease/setup, handover or settlement.",
            "A numerical-worker start happens after normal authorization and EXEC input; it is not a pre-TB1 cycle start.",
            "Attempts, failed/incomplete runs and retries remain distinct; native acceptance needs exact independent binding.",
            "This adapter never certifies full exposure, native receipts, startup provenance, 600s cadence or long-running success.",
            "Complete stable file snapshots are required; live partial files and missing endpoints remain incomplete evidence."
        ]
    }
    return document, diagnostic

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--input",type=Path,nargs="+",required=True)
    ap.add_argument("--out",type=Path,required=True)
    ap.add_argument("--run-id",required=True)
    ap.add_argument("--evidence-kind",choices=["live","fixture"],required=True)
    ap.add_argument("--nodes",nargs=4,default=["node-1","node-2","node-3","node-4"])
    args=ap.parse_args()
    require(sha(REDUCER)==REDUCER_SHA,"qualified timing reducer changed")
    require(sha(CONTRACT)==CONTRACT_SHA,"fixed runtime event contract changed")
    contract=json.loads(CONTRACT.read_text())
    rows,refs=load_records(args.input)
    doc,diagnostic=normalize(rows,run_id=args.run_id,expected_nodes=args.nodes,
                             evidence_kind=args.evidence_kind,contract=contract)
    doc["source"]={"description":"Worker events only; native selection unbound","files":refs}
    reducer=runpy.run_path(str(REDUCER),run_name="timing_reducer_import")
    report=reducer["analyze"](doc)
    out=args.out.resolve()
    require(out.parent.is_dir() and not out.exists(),"new evidence directory under an existing parent required")
    out.mkdir(mode=0o700)
    files={}
    for name,value in [("worker-occurrences.json",doc),("local-attempt-diagnostics.json",diagnostic),
                       ("timing-v3-unbound-report.json",report)]:
        p=out/name
        with p.open("x") as f: json.dump(value,f,ensure_ascii=False,indent=2,sort_keys=True);f.write("\n")
        files[name]=sha(p)
    manifest={"schema":"worker-occurrence-adapter-run-v1","created_at_utc":datetime.now(timezone.utc).isoformat(),
              "evidence_kind":args.evidence_kind,"run_id":args.run_id,"inputs":refs,
              "adapter_sha256":sha(Path(__file__)),"contract_sha256":sha(CONTRACT),
              "reducer_sha256":REDUCER_SHA,"outputs":files,
              "experiment_started":False,"native_acceptance_claimed":False,"synthetic":args.evidence_kind=="fixture"}
    with (out/"manifest.json").open("x") as f:json.dump(manifest,f,ensure_ascii=False,indent=2);f.write("\n")
    print(json.dumps({"output":str(out),"manifest_sha256":sha(out/"manifest.json"),
                      "rows":len(rows),"worker_instances":diagnostic["worker_instances"],
                      "status":diagnostic["status"],"evidence_kind":args.evidence_kind}))

if __name__=="__main__":
    main()
