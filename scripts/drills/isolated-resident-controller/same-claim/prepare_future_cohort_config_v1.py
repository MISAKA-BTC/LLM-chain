#!/opt/homebrew/bin/python3
"""Rebind an existing CohortContext to its authenticated descendant runtime.
Read-only native queries and EV-only output; no keys, signatures or runtime changes.
"""
from __future__ import annotations
import argparse, copy, hashlib, importlib.util, json, os, sys
from pathlib import Path
EV=Path("/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210")
PLAN=EV/"normal-owner-replacement-plan-420p.proposed.json"
PLAN_SHA="b6d12d89ba58c867ad829ba86618b2db5c08152440629940a74bccad4fc54ac0"
HELPER=EV/"restart_same_claim_cohort_locks_v6.py"
def need(ok,text):
    if not ok:raise RuntimeError(text)
def sha(path):
    with Path(path).open("rb") as stream:return hashlib.file_digest(stream,"sha256").hexdigest()
def ref(path):return dict(path=str(path),sha256=sha(path))
def read(path):return json.loads(Path(path).read_bytes())
def checked(item):
    p=Path(item["path"])
    need(set(item)=={"path","sha256"} and p.is_absolute() and p.is_file() and not p.is_symlink()
         and p.resolve()==p and sha(p)==item["sha256"],"changed or noncanonical reference")
    return p
def save(path,value):
    need(path.parent.resolve()==EV and not path.exists(),"new direct EV output file required")
    with path.open("x") as stream:json.dump(value,stream,indent=2);stream.write("\n");stream.flush();os.fsync(stream.fileno())
    return ref(path)
def ancestor(current,prior):
    for _ in range(64):
        if current==prior:return True
        row=read(checked(current))
        if row.get("schema")!="same-claim-current-runtime-context-v1":return False
        current=row["predecessorContext"]
    return False
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--runtime-context",type=Path,required=True);p.add_argument("--runtime-context-sha256",required=True)
    p.add_argument("--runtime-helper-sha256",required=True);p.add_argument("--previous-config",type=Path,required=True)
    p.add_argument("--out",type=Path,required=True);p.add_argument("--receipt",type=Path,required=True)
    a=p.parse_args();os.umask(0o077)
    need(sys.version_info>=(3,11) and sys.platform=="darwin","authorized Mac Python3.11+ required")
    need(sha(PLAN)==PLAN_SHA,"reviewed420P plan changed")
    href=dict(path=str(HELPER),sha256=a.runtime_helper_sha256);checked(href)
    rt=dict(path=str(a.runtime_context),sha256=a.runtime_context_sha256);checked(rt)
    spec=importlib.util.spec_from_file_location("replacement_runtime_config",HELPER)
    owner=importlib.util.module_from_spec(spec);spec.loader.exec_module(owner)
    current=owner.current_context(rt)
    top=read(checked(current["topology"]))
    need(len(top["profile"])==4 and top["profile"][0]=="devnet-1","actual topology paid profile differs")
    paid=top["profile"][1:]
    checked(dict(path=paid[0],sha256=paid[1]))
    p2=[]
    for node in top["node"]:
        argv=node["argv"];need(argv.count("--gc2-isolated-profile")==1,"exact native isolated profile argv required")
        i=argv.index("--gc2-isolated-profile")
        p2.append(dict(path=argv[i+1],sha256=argv[i+2]))
    need(len(p2)==4 and all(v==p2[0] for v in p2),"four native isolated profile arguments differ")
    checked(p2[0])
    observed=owner.capture(current,require_synced=True);head=observed["checkpoint"]
    c=copy.deepcopy(read(checked(ref(a.previous_config))))
    need(c.get("runtimeContext") and ancestor(rt,c["runtimeContext"]),
         "future metadata requires a descendant of the exact previous configuration runtime")
    c["previousContext"]=ref(a.previous_config)
    need(c["schema"]=="same-claim-cohort-config-v1","existing cohort configuration required")
    need(c["fundingPlan"]==ref(PLAN) and c["maximumAttempts"]==read(PLAN)["finiteSeries"]["maximumAttempts"]
         and c["maximumConcurrentCourtPools"]==10,"immutable existing finite funding/capacity policy differs")
    need(c["genesis"]==head["genesis"] and current["cliBinary"]==current["candidateValue"]["cli"],
         "runtime candidate/genesis identity differs")
    c.update(cli=current["cliBinary"],runtimeContext=rt,paidProfileArgs=paid,p2Profile=p2[0],consensusParamsId=head["params"],
        consensusScheduleId=head["schedule"],capacity=current.get("installedCapacity"),
        fundingPlan=ref(PLAN),maximumAttempts=read(PLAN)["finiteSeries"]["maximumAttempts"],
        maximumConcurrentCourtPools=10,status="ACTUAL_DESCENDANT_RUNTIME_BOUND_COHORT_CONFIGURATION")
    checked(c["p2Profile"])
    if c["capacity"]:checked(c["capacity"])
    confirmed=owner.capture(current,require_synced=True)
    need(confirmed["checkpoint"]==head and confirmed["processes"]==observed["processes"]
         and confirmed["clockSha256"]==observed["clockSha256"],"runtime source/process/held clock changed during metadata preparation")
    pending_before=[dict(node=n["node"],transactions=n["pendingTransactions"]) for n in observed["nodes"]]
    pending_after=[dict(node=n["node"],transactions=n["pendingTransactions"]) for n in confirmed["nodes"]]
    config=save(a.out,c)
    receipt=save(a.receipt,dict(schema="same-claim-future-cohort-context-preparation-v1",
        helper=ref(Path(__file__).resolve()),runtimeHelper=href,runtimeContext=rt,
        candidate=current["candidate"],initialOwnerRecovery=current["initialOwnerRecovery"],
        source=head,config=config,previousConfig=ref(a.previous_config),
        immutableIdentityAndFundingFieldsPreserved=True,grantsNewSigningAuthority=False,
        actualTopology=current["topology"],pendingBefore=pending_before,pendingAfter=pending_after,
        pendingNeedsWorkerReview=any(r["transactions"] for r in pending_before+pending_after),
        pendingAuthorizedByMetadataPreparation=False,signingKeysLoaded=0,privateKeyContentsRecorded=False,
        protectedFileDigestsVerified=True,signaturesCreated=0,transactionsSubmitted=0,runtimeOperations=0))
    print(json.dumps(dict(config=config,receipt=receipt,source=head),indent=2))
if __name__=="__main__":main()
