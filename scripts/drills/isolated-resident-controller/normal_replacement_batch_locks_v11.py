#!/opt/homebrew/bin/python3
"""Root-only bounded replacement batch using reviewed ordinary and native-worker pacing.
Prepare writes an immutable finite operation list. Execute never retries a signature,
never generates keys, and stops on an ambiguous send, unknown worker or incomplete tail.
"""
from __future__ import annotations
import argparse, hashlib, json, os, re, subprocess, sys, time
from pathlib import Path
from normal_owner_replacement_v2 import EV, PLAN_SHA, plan_file, current
from same_claim_cohorts import CohortContext
from same_claim_orchestrator import need, read, put, ref, check_ref
PY="/opt/homebrew/bin/python3"
LIFECYCLE=EV/"normal_owner_replacement_v2.py"
PREFLIGHT=EV/"retirement_source_preflight.py"
SCOPE=EV/"prepare_native_worker_scope_locks_v6.py"
PACER=EV/"advance_same_claim_workers_locks_v9.py"
PACING_PLAN=EV/"prepare_replacement_pacing_plan.py"
PLAN=EV/"normal-owner-replacement-plan-420p.proposed.json"
DEPENDENCIES=[LIFECYCLE,PREFLIGHT,SCOPE,PACER,PACING_PLAN,EV/"same_claim_cohorts.py",
              EV/"same_claim_orchestrator.py",EV/"same_claim_replacement_completion.py",
              EV/"collect_retirement_public_aux_v1.py",Path(__file__).resolve()]
def steps(stage):
    rows=[]
    if stage=="retirements":
        for order in range(1,9):
            if order<=5:rows.append(dict(kind="retirement-float",index=order))
            rows.append(dict(kind="retirement",index=order))
    else:
        for owner in range(4):
            rows.extend([dict(kind="owner-funding",index=owner),dict(kind="registration",index=owner)])
            if owner:rows.append(dict(kind="capability",index=owner))
    return rows
def remaining_replacement_reserve(head,stage,ordinal,before_blue,before_daa):
    """A necessary finite minimum, checked before this step creates an intent/signature.
    Actual native packing/clock is not promised. Existing per-edge bounds still apply.
    """
    need(stage in ("retirements","registrations"),"unknown replacement stage")
    sequence=steps(stage)
    need(type(ordinal) is int and 1<=ordinal<=len(sequence),"exact next replacement ordinal required")
    need(type(head.get("blue")) is int and head["blue"]>=0
         and type(head.get("daa")) is int and head["daa"]>=0,"actual integral native checkpoint required")
    need(type(before_blue) is int and before_blue==5750
         and type(before_daa) is int and before_daa>0,"original replacement clock bounds required")
    remaining=len(sequence)-ordinal+1+(len(steps("registrations")) if stage=="retirements" else 0)
    projected_last_source=head["blue"]+3*(remaining-1)
    need(head["blue"]+16<before_blue and projected_last_source+16<before_blue,
         "remaining replacement minimum plus final native reserve does not fit; no new signature")
    need(head["daa"]<before_daa,"original ROLE release DAA reached; no new signature")
    return dict(schema="same-claim-replacement-before-signature-reserve-v1",stage=stage,nextOrdinal=ordinal,
        sourceBlue=head["blue"],sourceDaa=head["daa"],remainingOperations=remaining,
        normalMinimumChildrenPerRemainingOperation=3,maximumChildrenPerCarrier=16,
        projectedLastSourceBlue=projected_last_source,exclusiveBlue=before_blue,exclusiveDaa=before_daa,
        minimumProjectionOnly=True,completionGuaranteed=False,nativeClockConversion=False,
        currentStepSignaturesCreated=0,currentStepTransactionsSubmitted=0)
def receipt_identity(v):
    need(v["schema"]=="same-claim-replacement-ordinary-acceptance-v1"
         and v["planSha256"]==PLAN_SHA and v["selectedAcceptanceVerified"] is True,
         "actual typed replacement acceptance required")
    sub=v["submitted"]
    if sub["schema"]=="same-claim-replacement-transfer-submitted-v1":
        purpose=read(check_ref(sub["review"]))["purpose"]
        if purpose["kind"]=="ordinary-retirement-fee-float":return dict(kind="retirement-float",index=purpose["order"])
        need(purpose["kind"]=="replacement-collateral-and-registration-fee","unknown funding purpose")
        return dict(kind="owner-funding",index=purpose["owner"])
    if sub["schema"]=="same-claim-retirement-submitted-v1":
        need(v["lifecycle"]["kind"]=="retirement","missing native Retiring proof")
        return dict(kind="retirement",index=read(check_ref(sub["preflight"]))["order"])
    if sub["schema"]=="same-claim-replacement-registration-submitted-v1":
        need(v["lifecycle"]["kind"]=="registration","missing native registration proof")
        return dict(kind="registration",index=sub["owner"])
    need(sub["schema"]=="same-claim-replacement-capability-submitted-v1"
         and v["lifecycle"]["kind"]=="capability","unknown accepted carrier")
    return dict(kind="capability",index=sub["owner"])
def prepare(a):
    plan=plan_file(PLAN);ctx=CohortContext(a.cohort_config);runtime=ctx.c["runtimeContext"];check_ref(runtime)
    need(re.fullmatch(r"[a-z][a-z0-9-]{2,55}",Path(a.run_directory).name),"simple unique batch directory name required")
    run=Path(a.run_directory)
    need(run.parent.resolve()==EV and not run.exists(),"new direct EV batch directory required")
    all_steps=steps(a.stage);prior=[ref(p) for p in a.prior_accepted]
    need([receipt_identity(read(check_ref(r))) for r in prior]==all_steps[:len(prior)],"prior acceptances must be the exact completed prefix")
    remaining=all_steps[len(prior):]
    need(1<=a.count<=len(remaining),"finite requested operation count exceeds remaining fixed stage")
    if a.stage=="registrations":
        from normal_owner_replacement_v2 import load_keys
        need(a.keys is not None,"actual four native replacement key receipt required")
        load_keys(a.keys,plan)
    else:need(a.keys is None,"retirement stage cannot generate or register keys")
    with ctx.peers() as peers:
        head,_=current(ctx,peers,plan)
        snap,_=ctx.snapshot(peers,True)
        need(snap["fleet"]["checkpoint"]==head,"batch source moved")
    dependencies=[ref(p) for p in DEPENDENCIES]
    need(next(r for r in dependencies if r["path"]==str(PACER))["sha256"]==a.worker_helper_sha256
         and next(r for r in dependencies if r["path"]==str(SCOPE))["sha256"]==a.scope_helper_sha256,
         "caller-reviewed native worker helper pins differ")
    value=dict(schema="same-claim-bounded-replacement-batch-v1",plan=ref(PLAN),config=ref(ctx.path),
        runtimeContext=runtime,stage=a.stage,initialSource=head,initialCalendar=snap["calendar"],
        completedPrefix=prior,steps=remaining[:a.count],firstStep=len(prior)+1,runDirectory=str(run),
        keys=ref(a.keys) if a.keys else None,dependencies=dependencies,
        maximumAttempts=plan["finiteSeries"]["maximumAttempts"],maximumConcurrentCourtPools=10,
        beforeBlue=plan["chain"]["retirementDeadlineExclusiveBlue"],maximumWallSeconds=7200,
        normalMinimumChildrenPerCarrier=3,maximumChildrenPerCarrierIncludingWorkers=16,
        automaticRetry=False,automaticResigning=False,keyGeneration=False,withdrawals=False)
    print(json.dumps(ref(put(a.out,value)),indent=2))
def execute(a):
    p=read(check_ref(dict(path=str(Path(a.batch)),sha256=a.batch_sha256)))
    need(p["schema"]=="same-claim-bounded-replacement-batch-v1" and p["plan"]==ref(PLAN),"unknown fixed replacement batch")
    plan=plan_file(PLAN);ctx=CohortContext(check_ref(p["config"]))
    need(ctx.c["runtimeContext"]==p["runtimeContext"] and p["maximumAttempts"]==plan["finiteSeries"]["maximumAttempts"],
         "batch runtime or finite series authority changed")
    sequence=steps(p["stage"]);prefix=p["completedPrefix"]
    need([receipt_identity(read(check_ref(r))) for r in prefix]==sequence[:len(prefix)]
         and p["firstStep"]==len(prefix)+1
         and p["steps"]==sequence[len(prefix):len(prefix)+len(p["steps"])],"batch operation order differs")
    need(p["steps"] and len(p["steps"])<=13 and p["beforeBlue"]==5750
         and p["maximumWallSeconds"]==7200 and p["normalMinimumChildrenPerCarrier"]==3
         and p["maximumChildrenPerCarrierIncludingWorkers"]==16
         and p["automaticRetry"] is False and p["automaticResigning"] is False
         and p["keyGeneration"] is False and p["withdrawals"] is False,"batch scope broadened")
    deps={r["path"]:r for r in p["dependencies"]}
    need(set(deps)==set(map(str,DEPENDENCIES)),"batch dependency coverage differs")
    for r in deps.values():check_ref(r)
    if not a.execute:
        print(json.dumps(dict(state="prepared-only",batch=ref(a.batch),steps=p["steps"]),indent=2));return
    run=Path(p["runDirectory"]);need(run.parent.resolve()==EV,"batch outside EV")
    run.mkdir(mode=0o700,exist_ok=True)
    put(run/"binding.json",dict(batch=ref(a.batch),helper=ref(Path(__file__).resolve()),automaticResigning=False))
    accepted=list(prefix);expected_head=p["initialSource"];start=time.monotonic()
    for ordinal,step in enumerate(p["steps"],p["firstStep"]):
        completed=run/f"step-{ordinal:02d}-accepted.json"
        if completed.exists():
            prior=read(completed);check_ref(prior["accepted"])
            need(prior["step"]==step and receipt_identity(read(check_ref(prior["accepted"])))==step,"retained completion differs")
            accepted.append(prior["accepted"]);expected_head=read(check_ref(prior["accepted"]))["source"];continue
        need(time.monotonic()-start<p["maximumWallSeconds"],"finite batch wall budget exhausted; prior accepted operations retained")
        for r in deps.values():check_ref(r)
        with ctx.peers() as peers:
            head,_=current(ctx,peers,plan)
            need(head==expected_head,"source advanced outside completed batch; fresh reviewed batch required")
        try:
            reserve=remaining_replacement_reserve(head,p["stage"],ordinal,p["beforeBlue"],
                p["initialCalendar"]["rounds"][2]["releaseFromDaa"])
        except BaseException as error:
            put(run/f"step-{ordinal:02d}-before-signature-hold.json",dict(step=step,source=head,
                phase="before-signature-reserve",errorType=type(error).__name__,message=str(error),
                currentStepSignaturesCreated=0,currentStepTransactionsSubmitted=0,
                nativeClockChangedByThisGuard=False,automaticRetry=False))
            raise
        put(run/f"step-{ordinal:02d}-remaining-reserve.json",reserve)
        label=run.name+f"-{ordinal:02d}-"+step["kind"]+"-"+str(step["index"])
        paths={k:EV/(label+"-"+k) for k in ("inventory","quote","send","scope","advance-plan","advance-review","advance-operation","accept")}
        need(not any(v.exists() for v in paths.values()),"retained partial operation exists; inspect it, never re-sign automatically")
        put(run/f"step-{ordinal:02d}-intent.json",dict(step=step,source=head,paths={k:str(v) for k,v in paths.items()},
            automaticRetry=False,automaticResigning=False))
        phase="fresh-native-quote"
        def call(name,helper,args):
            check_ref(deps[str(helper)])
            argv=[PY,"-B",str(helper),*map(str,args)]
            result=subprocess.run(argv,capture_output=True,text=True,stdin=subprocess.DEVNULL,
                env={k:v for k,v in os.environ.items() if not k.startswith("MISAKA_")})
            put(run/f"step-{ordinal:02d}-{name}.json",dict(argv=argv,exit=result.returncode,
                stdout=result.stdout,stderr=result.stderr,automaticRetry=False,privateInputProvidedByCoordinator=False))
            need(result.returncode==0,"bounded operation stopped at "+name+"; retain pending data and never re-sign")
        common=["--cohort-config",ctx.path];kind=step["kind"];number=step["index"]
        def previous(kind,index):
            matches=[r for r in accepted if receipt_identity(read(check_ref(r)))==dict(kind=kind,index=index)]
            need(len(matches)==1,"exact preceding acceptance missing");return check_ref(matches[0])
        try:
            if kind=="retirement":
                call("inventory",PREFLIGHT,["inventory","--out",paths["inventory"]])
                call("quote",PREFLIGHT,["quote",*common,"--inventory",paths["inventory"]/"inventory.json",
                    "--order",number,"--out",paths["quote"]])
                send=["run-retire","--preflight",paths["quote"]/"retirement-fee-preflight.json"]
            elif kind in ("retirement-float","owner-funding"):
                options=["--retire-order",number] if kind=="retirement-float" else ["--owner",number,"--keys",check_ref(p["keys"])]
                call("quote",LIFECYCLE,[*common,"quote-transfer",*options,"--out",paths["quote"]])
                send=["run-transfer","--review",paths["quote"]/"transfer-review.json"]
            elif kind=="registration":
                call("quote",LIFECYCLE,[*common,"quote-register","--owner",number,"--keys",check_ref(p["keys"]),
                    "--funding-acceptance",previous("owner-funding",number),"--out",paths["quote"]])
                send=["run-register","--review",paths["quote"]/"registration-review.json"]
            else:
                need(kind=="capability","unknown batch mutation")
                call("quote",LIFECYCLE,[*common,"quote-capability","--owner",number,"--keys",check_ref(p["keys"]),
                    "--registration-acceptance",previous("registration",number),"--out",paths["quote"]])
                send=["run-capability","--review",paths["quote"]/"capability-review.json"]
            phase="single-native-submission"
            call("send",LIFECYCLE,[*common,*send,"--out",paths["send"],"--execute"])
            submitted=paths["send"]/"submitted.json";need(submitted.is_file(),"exact public pending receipt missing")
            phase="native-worker-scope"
            call("scope",SCOPE,["--runtime-context",p["runtimeContext"]["path"],"--runtime-context-sha256",p["runtimeContext"]["sha256"],
                *common,"--before-blue",5750,"--before-daa",p["initialCalendar"]["rounds"][2]["releaseFromDaa"],"--out",paths["scope"]])
            call("advance-plan",PACING_PLAN,[*common,"--submitted",submitted,"--worker-scope",paths["scope"]/"worker-scope.json",
                "--out",paths["advance-plan"]])
            advance=paths["advance-plan"]/"advance-plan.json";advance_ref=ref(advance);phase="reviewed-mixed-native-pacing"
            call("advance-review",PACER,["review","--plan",advance,"--plan-sha256",advance_ref["sha256"],"--out",paths["advance-review"]])
            review=paths["advance-review"]/"review.json"
            call("advance-execute",PACER,["execute","--plan",advance,"--plan-sha256",advance_ref["sha256"],
                "--review",review,"--review-sha256",ref(review)["sha256"],"--out",paths["advance-operation"]])
            operation=read(paths["advance-operation"]/"operation.json")
            need(operation["status"]=="PASS" and operation["completedRequestedTarget"] is True and operation["proofTailComplete"] is True
                 and operation["permitAbsent"] and operation["floorParentAbsent"],"mixed native proof tail incomplete")
            phase="typed-native-acceptance"
            call("accept",LIFECYCLE,[*common,"accept","--submitted",submitted,"--out",paths["accept"]])
            proof=ref(paths["accept"]/"accepted.json")
            need(receipt_identity(read(check_ref(proof)))==step,"accepted native lifecycle differs")
            put(completed,dict(step=step,accepted=proof,pacing=ref(paths["advance-operation"]/"operation.json")))
            accepted.append(proof);expected_head=read(check_ref(proof))["source"]
            print(json.dumps(dict(completed=step,receipt=proof,source=expected_head)),flush=True)
        except BaseException as error:
            put(run/f"step-{ordinal:02d}-stopped.json",dict(phase=phase,step=step,errorType=type(error).__name__,message=str(error),
                pendingReceipt=str(paths["send"]/"submitted.json"),automaticRetry=False,automaticResigning=False,
                nextAction="Inspect retained pending and native receipts. Continue an existing transaction with pacing/acceptance only."))
            raise
    result=put(run/"completed.json",dict(schema="same-claim-bounded-replacement-batch-completed-v1",batch=ref(a.batch),
        accepted=accepted,source=expected_head,finiteStageOnly=True,sameClaimSettlementNotInferred=True))
    print(json.dumps(ref(result),indent=2))
def main():
    p=argparse.ArgumentParser(description=__doc__);s=p.add_subparsers(dest="mode",required=True)
    q=s.add_parser("prepare");q.add_argument("--cohort-config",required=True)
    q.add_argument("--stage",choices=("retirements","registrations"),required=True);q.add_argument("--keys")
    q.add_argument("--prior-accepted",nargs="*",default=[]);q.add_argument("--count",type=int,required=True)
    q.add_argument("--worker-helper-sha256",required=True);q.add_argument("--scope-helper-sha256",required=True)
    q.add_argument("--run-directory",required=True);q.add_argument("--out",required=True)
    q=s.add_parser("execute");q.add_argument("--batch",required=True);q.add_argument("--batch-sha256",required=True);q.add_argument("--execute",action="store_true")
    a=p.parse_args();os.umask(0o077)
    need(sys.version_info>=(3,11) and sys.platform=="darwin","authorized Mac Python3.11+ required")
    prepare(a) if a.mode=="prepare" else execute(a)
if __name__=="__main__":main()
