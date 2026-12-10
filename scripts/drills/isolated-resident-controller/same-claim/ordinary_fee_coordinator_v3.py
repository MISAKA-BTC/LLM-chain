#!/opt/homebrew/bin/python3
"""Finite ordinary fee-coin preparation using the current pinned native wallet.
Preparation is public-only. Root execution uses exact four-peer unsigned quotes,
one held parent, immutable intents, and ordinary native selected acceptance.
"""
from __future__ import annotations
import argparse, contextlib, copy, hashlib, importlib.util, json, os, re, subprocess, sys, time
from pathlib import Path
from same_claim_orchestrator_v2 import EV, FLEET, need, read, put, ref, check_ref, same, token, h64, FEE_GROUPS
from same_claim_cohorts import CohortContext, ordinary_plans, successor_calendar, holder_routes
from normal_owner_replacement import run_native, treasury, TREASURY, json_output
from retirement_source_preflight import protected_points, decimal, PLAN_SHA

HOME_DIR = EV/"ordinary-fee-coins"
PLAN_FILE = EV/"normal-owner-replacement-plan-420p.proposed.json"
SEND_FEE = 250000
COMMON_COIN = 25000000
ATTEMPT_COIN = 300000000
FLOAT = 5000000000
COUNTS = {1:16, 2:13, 3:16, 4:16}
WIRE = ("version","inputs","outputs","lockTime","subnetworkId","gas","payload","mass")

def module(item,name):
    path=check_ref(item);spec=importlib.util.spec_from_file_location(name,path)
    value=importlib.util.module_from_spec(spec);spec.loader.exec_module(value);return value

def ancestor(current,prior,field="predecessorContext"):
    for _ in range(96):
        if current==prior:return True
        row=read(check_ref(current))
        if row.get("schema")!="same-claim-current-runtime-context-v1":return False
        current=row[field]
    return False

def runtime(ctx,helper):
    m=module(helper,"fee_coin_runtime");c=m.current_context(ctx.c["runtimeContext"])
    need(c["cliBinary"]==ctx.c["cli"] and c.get("installedCapacity")==ctx.c.get("capacity"),
         "current CLI/capacity differs from actual runtime context")
    return m,c

def held(ctx,m,c,*,empty=False):
    before=m.capture(c,require_synced=True);h=before["checkpoint"]
    need(before["permitAbsent"] and not (FLEET/"variable-clock/heartbeat-permit.json").exists()
         and not (FLEET/"variable-clock/floor-parent").exists(),"normal fee preparation requires a held clock")
    need(h["genesis"]==ctx.genesis and h["params"]==ctx.c["consensusParamsId"]
         and h["schedule"]==ctx.c["consensusScheduleId"],"fee context has stale native identity")
    if empty:need(not before["nodes"][0]["pendingTransactions"],"new financial round requires empty four-peer mempools")
    return before

def exact(ctx,m,c,before,allowed=None):
    now=held(ctx,m,c)
    need(now["checkpoint"]==before["checkpoint"] and now["clockSha256"]==before["clockSha256"]
         and now["processes"]==before["processes"],"held source/clock/process changed")
    if allowed is not None:
        need({t["id"] for t in now["nodes"][0]["pendingTransactions"]}==set(allowed),
             "unexpected pending transaction before signing; preserve submitted prefix and review workers")
    return now

def public_identities(ctx):
    e=FLEET/"evidence";prefix=FLEET.name
    paths={
        "owner":e/(prefix+"-generation5-miner-initial-funds.json"),
        "worker":e/(prefix+"-generation5-worker-initial-funds.json"),
        "supplier":e/(prefix+"-generation5-supplier-pairs.json"),
    }
    a=read(paths["owner"])["funding"];b=read(paths["worker"])["funding"]
    owner=next(x["output"] for x in a if x["miner"]==6)
    worker=next(x["output"] for x in b if x["miner"]==6)
    supplier=next(x["outputs"][0] for x in read(paths["supplier"])["suppliers"] if x["bond"]==4)
    out={}
    for label,coin,key,node in [
        ("owner",owner,FLEET/"studio-owner-6/miner-owner.seed",3),
        ("worker",worker,FLEET/"paid-workers-6/fee-payer.seed",3),
        ("supplier",supplier,FLEET/"node-1/keys/bond-4-owner.seed",1)]:
        out[label]=dict(address=coin["address"],script=coin["utxoEntry"]["scriptPublicKey"],
            keyPath=str(key),node=node,publicProvenance=ref(paths[label]))
    for row in ctx.c["holders"]:
        n=row["node"];out["holder"+str(n)]=dict(address=row["feeAddress"],script=row["feeScriptPublicKey"],
            keyPath=row["feeKeyPath"],node=n,publicProvenance=ref(ctx.path))
    out["gc2"]=out["holder2"]
    address,script=treasury(read(PLAN_FILE))
    out["treasury"]=dict(address=address,script=script,keyPath=str(TREASURY),node=1,
        publicProvenance=ref(EV/"panel_and_series_funding_plan.json"))
    for value in out.values():
        need(value["address"].startswith("misakadev:") and value["script"].startswith("000076c440")
             and value["script"].endswith("88a6"),"retained fee identity has another script/network")
    return out

def collect_points(value,points):
    if isinstance(value,dict):
        if set(("transactionId","index"))<=value.keys():
            with contextlib.suppress(Exception):points.add(token(value))
        for key,child in value.items():
            if key in ("point","outpoint") and isinstance(child,str) and re.fullmatch("[0-9a-f]{128}:[0-9]+",child):
                points.add(child)
            collect_points(child,points)
    elif isinstance(value,list):
        for child in value:collect_points(child,points)

def protected():
    points,provenance=protected_points()
    points=set(points)
    _,ordinary=ordinary_plans();points|=ordinary
    files=set(FLEET.glob("*studio-staged.json"))
    files.update(FLEET.glob("generation-*-binding-*-fee.json"))
    files.update((FLEET/"evidence").glob("*-supplier-pairs.json"))
    files.update((FLEET/"evidence").glob("*fee-outputs-selected.json"))
    files.update(FLEET.glob("*worker-fees-staged.json"))
    for name in ("shared-exec-inbox/sponsor-funding.json","initial-panel-provider/fee.json"):
        p=FLEET/name
        if p.exists():files.add(p)
    for p in files:collect_points(read(p),points)
    for p in EV.glob("**/funding-ledger/*.json"):
        v=read(p);points.update(v.get("outpoints",[]))
    for p in (HOME_DIR/"allocated").glob("*.json") if (HOME_DIR/"allocated").exists() else []:
        v=read(p);points.update(v["outpoints"])
    # Accepted rows remain authoritative even if an interrupted final ledger append is absent.
    for p in (HOME_DIR/"runs").glob("*/round-*/accepted.json") if (HOME_DIR/"runs").exists() else []:
        for row in read(p)["transactions"]:
            if row["action"]["kind"]!="pool":points.add(token(row["outputs"][0]["outpoint"]))
    return points,dict(retirementProtection=provenance,legacyFiles=[ref(p) for p in sorted(files)])

def pools(peers):
    rows=[p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"] for p in peers]
    wire=lambda entries:sorted([dict(id=e["transaction"]["verboseData"]["transactionId"],
        **{k:e["transaction"][k] for k in WIRE}) for e in entries],key=lambda x:x["id"])
    same([wire(r) for r in rows],"four pending transaction bodies differ")
    return rows

def wallet_public(ctx,identity):
    values=[]
    for n in range(1,5):
        v=ctx.query(n,"wallet","utxo","list","--address",identity["address"],"--recent",10000)
        v["recent"].sort(key=lambda r:r["outpoint"])
        need(v["total"]==len(v["recent"]),"native wallet inventory is truncated")
        values.append(v)
    return same(values,"four native public wallet views differ")

def available_max(wallet):
    return max([int(r["sompi"]) for r in wallet["recent"] if r["mature"] and not r["bonded"]
        and not r["reserved"] and not r.get("heldByVesting",False)]+[0])

def quote(ctx,peers,head,payer,payee,amount,path,expected=None):
    values=[]
    for n in range(1,5):
        qfile=path/f"node-{n}.quote.json"
        answer=ctx.query(n,"wallet","quote-send","--from",payer["address"],"--to",payee["address"],
            "--amount",decimal(amount),"--maximum-fee-sompi",SEND_FEE,"--out",qfile)
        need(answer["ok"] and answer["unsigned"] and answer["withinLimits"]
             and answer["privateKeysRead"]==answer["signaturesCreated"]==answer["transactionsSubmitted"]==0,
             "current native unsigned quote refused fee or mass")
        values.append(dict(node=n,file=ref(qfile),quote=read(qfile),reply=answer))
    q=same([v["quote"] for v in values],"four exact native send quotes differ")
    need(q["checkpoint"]==head["block"] and q["genesis"]==ctx.genesis
         and q["consensusParamsId"]==head["params"] and q["consensusScheduleId"]==head["schedule"]
         and q["from"]==payer["address"] and q["to"]==payee["address"] and q["amountSompi"]==amount
         and q["maximumFeeSompi"]==SEND_FEE and q["feeSompi"]==SEND_FEE and q["changeSompi"]>0
         and len(q["inputs"])==1 and not q["coinbaseOnly"],"quote differs from bounded one-input/two-output send")
    coin=q["inputs"][0];point=token(coin["outpoint"]);guard,provenance=protected()
    need(point not in guard and not coin["utxoEntry"]["isCoinbase"]
         and coin["utxoEntry"]["scriptPublicKey"]==payer["script"],"quote selected an old authorized/reserved/nonordinary input")
    if expected:need(coin==dict(outpoint=expected["outpoint"],utxoEntry=expected["utxoEntry"]),
        "native largest-first selected another input; no manual override or automatic extra funding")
    for peer in peers:
        bond=peer.call("getPalwBondDetail",dict(bond=point))
        need(bond["available"] and not bond["found"],"fee source is a registered Bond")
        live=peer.call("getUtxosByAddresses",dict(addresses=[payer["address"]]))["entries"]
        need(dict(address=payer["address"],**coin) in live,"quoted ordinary input is not the actual live UTXO")
    need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"source moved during native fee quote")
    return dict(quotes=values,quote=values[0]["file"],protected=provenance)

def dependencies():
    names=["ordinary_fee_coordinator.py","same_claim_orchestrator_v2.py","same_claim_cohorts.py",
        "normal_owner_replacement.py","retirement_source_preflight.py","collect_retirement_public_aux_v1.py","same_claim_orchestrator.py"]
    return [ref(EV/n) for n in names]

def check_plan(plan,ctx):
    need(plan["schema"]=="same-claim-ordinary-fee-coin-plan-v1" and plan["fundingPlan"]==ref(PLAN_FILE)
         and plan["fundingPlan"]["sha256"]==PLAN_SHA,"unknown ordinary fee plan")
    for row in plan["dependencies"]:check_ref(row)
    need(plan["genesis"]==ctx.genesis and ancestor(ctx.c["runtimeContext"],plan["initialRuntimeContext"]),
         "fee operation context does not descend from its reviewed runtime")
    ids=public_identities(ctx)
    for k,v in plan["identities"].items():
        need(all(ids[k][f]==v[f] for f in ("address","script","keyPath","node")),"fee payer identity changed")
    need(plan["maximumAttempts"]==read(PLAN_FILE)["finiteSeries"]["maximumAttempts"],"finite trial budget changed")
    return ids

def prepare(ctx,args):
    need(read(PLAN_FILE)["finiteSeries"]["allocateFeesByImminentCohortAndAttempt"],"plan does not authorize scoped allocations")
    helper=dict(path=str(args.runtime_helper.resolve()),sha256=args.runtime_helper_sha256)
    need(Path(helper["path"]).parent==EV,"runtime helper must be the explicitly reviewed EV helper")
    m,c=runtime(ctx,helper);before=held(ctx,m,c,empty=True);head=before["checkpoint"]
    need(head["blue"]<args.before_blue and head["daa"]<args.before_daa,"requested preparation window closed")
    ids=public_identities(ctx);maximum=read(PLAN_FILE)["finiteSeries"]["maximumAttempts"]
    allocation=[];groups=[];wallets={}
    label=("cohort-"+str(args.number).zfill(4)) if args.kind=="cohort" else ("attempt-"+str(args.number).zfill(2))
    need(not (HOME_DIR/"slots"/(label+".json")).exists(),"this finite fee set already has a retained plan")
    need(args.out.is_absolute() and args.out.is_relative_to(EV) and not args.out.exists(),"new EV plan file required")
    previous=list((HOME_DIR/"runs").glob(label+"-prep-*")) if (HOME_DIR/"runs").exists() else []
    run=HOME_DIR/"runs"/(label+"-prep-"+str(len(previous)).zfill(3))
    need(not run.exists(),"public preparation directory already exists")
    run.mkdir(mode=0o700,parents=True)
    if args.kind=="cohort":
        need(args.maximum_cohort_float_sompi is not None and args.maximum_cohort_float_sompi>0,
             "explicit finite cohort allocation ceiling is required")
        with ctx.peers() as peers:
            snap,rows=ctx.snapshot(peers,True);cal=snap["calendar"]
        need(cal["epoch"]<args.number<=cal["epoch"]+maximum+4,"cohort fee set is outside bounded continuations")
        existing=list((HOME_DIR/"slots").glob("cohort-*.json")) if (HOME_DIR/"slots").exists() else []
        need(len(existing)<maximum+4,"finite successor fee-set count exhausted; no automatic extra cohort allocation")
        for n,count in COUNTS.items():
            payer="holder"+str(n);wallet=wallet_public(ctx,ids[payer]);wallets[payer]=wallet
            largest=available_max(wallet)
            # Keep the rolling source strictly larger than every old selectable coin.
            # No old fee input is selected, even if the native wallet cannot see its remote reservation.
            amount=max(largest,COMMON_COIN)+count*(COMMON_COIN+SEND_FEE)+1
            groups.append(dict(id=payer,payer=payer,count=count,coinSompi=COMMON_COIN,poolSompi=amount))
            allocation.append(dict(label="pool-"+payer,payer="treasury",payee=payer,amountSompi=amount,
                kind="pool",group=payer))
        limit=args.maximum_cohort_float_sompi
    else:
        need(1<=args.number<=maximum,"attempt exceeds the adopted finite maximum")
        for payer,count in [("owner",9),("worker",12)]:
            wallet=wallet_public(ctx,ids[payer]);wallets[payer]=wallet
            last_source=FLOAT-(count-1)*(ATTEMPT_COIN+SEND_FEE)
            need(last_source>available_max(wallet) and last_source>ATTEMPT_COIN+SEND_FEE,
                 "5B ordinary pool cannot remain native largest-first through this attempt; do not fund or reuse an old coin")
            groups.append(dict(id=payer,payer=payer,count=count,coinSompi=ATTEMPT_COIN,poolSompi=FLOAT))
            allocation.append(dict(label="pool-"+payer,payer="treasury",payee=payer,amountSompi=FLOAT,kind="pool",group=payer))
        for i in range(2):allocation.append(dict(label="supplier-"+str(i),payer="treasury",payee="supplier",amountSompi=FLOAT,kind="leaf",group="supplier",ordinal=i))
        for name in ("serviceBudget","planFee","dealFee","ordinaryC1"):
            allocation.append(dict(label="gc2-"+name,payer="treasury",payee="gc2",amountSompi=FLOAT,kind="leaf",group="gc2",name=name))
        limit=int(read(PLAN_FILE)["finiteSeries"]["feeBudgetsRetainedFromRejectedPlanAsUpperPlanningAmounts"]["freshOriginalFloatPerJobSompi"])+int(read(PLAN_FILE)["finiteSeries"]["feeBudgetsRetainedFromRejectedPlanAsUpperPlanningAmounts"]["freshGc2FloatPerJobSompi"])
        need(limit==45000000000,"original per-attempt float budget changed")
    need(sum(a["amountSompi"] for a in allocation)<=limit,"finite ordinary float budget exceeded")
    with ctx.peers() as peers:
        d=run/"initial-treasury-review";d.mkdir(mode=0o700)
        first=allocation[0];q=quote(ctx,peers,head,ids["treasury"],ids[first["payee"]],first["amountSompi"],d)
    exact(ctx,m,c,before,[])
    qv=read(check_ref(q["quote"]));initial=dict(address=ids["treasury"]["address"],**qv["inputs"][0])
    physical_count=sum(g["count"] for g in groups)+sum(a["kind"]=="leaf" for a in allocation)
    minimum_rounds=len(allocation)+max(g["count"] for g in groups)
    need(head["blue"]+3*minimum_rounds<args.before_blue,
         "even the ordinary minimum proof-edge budget does not fit; do not start this fee set in this window")
    need(physical_count==(61 if args.kind=="cohort" else 27),"fee set has another shape")
    plan=dict(schema="same-claim-ordinary-fee-coin-plan-v1",fundingPlan=ref(PLAN_FILE),genesis=ctx.genesis,
        kind=args.kind,number=args.number,label=label,run=str(run),maximumAttempts=maximum,
        initialRuntimeContext=ctx.c["runtimeContext"],initialContext=ref(ctx.path),runtimeHelper=helper,
        maximumSuccessorFeeSets=maximum+4,
        source=head,beforeBlue=args.before_blue,beforeDaa=args.before_daa,
        pacingMode=args.pacing_mode,proofChildrenPerRound=16 if args.pacing_mode=="workers" else 3,
        identities=ids,allocations=allocation,groups=groups,initialTreasuryCoin=initial,
        initialTreasuryQuote=q,wallets=wallets,physicalCoinCount=physical_count,
        maximumAllocatedSompi=limit,plannedAllocatedSompi=sum(a["amountSompi"] for a in allocation),
        maximumOrdinarySendFeeSompi=SEND_FEE,maximumTransactions=len(allocation)+sum(g["count"] for g in groups),
        maximumTotalOrdinarySendFeesSompi=SEND_FEE*(len(allocation)+sum(g["count"] for g in groups)),
        minimumRounds=minimum_rounds,minimumSelectedEdgesExcludingWorkers=3*minimum_rounds,
        futureBlueDaaConversionAssumed=False,workerOrFutureClockThroughputGuaranteed=False,
        packetFeesSompi=700000 if args.kind=="cohort" else 5000000,
        allocationBudgetIsNotAFee=True,ordinarySendFeeSeparateFromPacketCaps=True,
        assignsPacketNames=False,signsWorkAuthority=False,requiresActualKey06HcrBeforeCohortAssignment=True,
        dependencies=dependencies(),privateKeyReads=0,signaturesCreated=0,transactionsSubmitted=0)
    file=put(args.out,plan);put(HOME_DIR/"slots"/(label+".json"),dict(plan=ref(file),scope="one finite physical fee set; no packet assignment"))
    return dict(plan=ref(file),allocationSompi=plan["plannedAllocatedSompi"],coins=physical_count,
        maximumTransactions=plan["maximumTransactions"],minimumOrdinaryRounds=len(allocation)+max(g["count"] for g in groups))

def progress(plan):
    run=Path(plan["run"]);accepted=[];seen=set();actions={};leaves=[];tails={}
    treasury_coin=plan["initialTreasuryCoin"]
    for p in sorted(run.glob("round-*/accepted.json")):
        v=read(p);need(v["schema"]=="same-claim-ordinary-fee-round-accepted-v1" and v["plan"]==plan["_ref"],"accepted fee round belongs to another plan")
        check_ref(v["submission"]);check_ref(v["pacing"])
        for row in v["transactions"]:
            a=row["action"];need(a["label"] not in seen,"duplicate fee action acceptance");seen.add(a["label"])
            actions[a["label"]]=row;outputs=row["outputs"]
            if a["payer"]=="treasury":treasury_coin=outputs[1]
            if a["kind"]=="pool":tails[a["group"]]=outputs[0]
            elif a["kind"]=="split":
                tails[a["group"]]=outputs[1];leaves.append(dict(action=a,coin=outputs[0],sourceEvidence=ref(p)))
            else:leaves.append(dict(action=a,coin=outputs[0],sourceEvidence=ref(p)))
        accepted.append(ref(p))
    for p in run.glob("round-*"):
        if (p/"intent.json").exists() and not (p/"accepted.json").exists():
            raise RuntimeError("an earlier native round has an unresolved intent; inspect pending/selected evidence, never automatically re-sign")
    return dict(actions=actions,leaves=leaves,tails=tails,treasury=treasury_coin,accepted=accepted)

def next_actions(plan,state):
    for a in plan["allocations"]:
        if a["label"] not in state["actions"]:return [dict(a,expectedInput=state["treasury"])]
    actions=[]
    for g in plan["groups"]:
        count=sum(l["action"].get("group")==g["id"] and l["action"]["kind"]=="split" for l in state["leaves"])
        if count<g["count"]:
            actions.append(dict(label=g["id"]+"-coin-"+str(count).zfill(3),kind="split",group=g["id"],ordinal=count,
                payer=g["payer"],payee=g["payer"],amountSompi=g["coinSompi"],expectedInput=state["tails"][g["id"]]))
    need(len({plan["identities"][a["payer"]]["address"] for a in actions})==len(actions),"parallel fee rounds must use independent payer addresses")
    return actions

def bounded(head,plan):
    need(head["blue"]<plan["beforeBlue"] and head["daa"]<plan["beforeDaa"],"finite ordinary fee preparation bound reached")

PARALLEL_WORKER={"path":str(EV/"advance_same_claim_workers_locks_v8.py"),"sha256":"65bde0df18c474acb08f3591eefe4ae9f3c4c61e32dbfc7ec868a6e06762320b"}
PARALLEL_SCOPE={"path":str(EV/"prepare_native_worker_scope_locks_v6.py"),"sha256":"f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e"}

def pending_mass_selection(plan,reviews):
    """Bound pending work, while unchanged native templates choose each block."""
    need(isinstance(reviews,list) and reviews,"exact nonempty native quote list required")
    quotes=[read(check_ref(value["quote"])) for value in reviews]
    limits={q["maxBlockMass"] for q in quotes}
    need(len(limits)==1 and all(type(q["maxBlockMass"]) is int and q["maxBlockMass"]>0 for q in quotes),
         "native mass limits differ")
    maximum=next(iter(limits));fields=("computeMass","transientMass","storageMass")
    need(all(type(q[k]) is int and q[k]>=0 for q in quotes for k in fields),"native quote mass must be nonnegative integers")
    totals={k:0 for k in fields};chosen=[]
    parallel=plan["kind"]=="cohort" and plan["pacingMode"]=="workers"
    if parallel:
        need(maximum==500000 and plan["proofChildrenPerRound"]==16 and 1<=len(reviews)<=4,
             "exact current native mass, sixteen-child bound and at most four independent pending actions required")
        payers=[];points=[];labels=[]
        for value,q in zip(reviews,quotes,strict=True):
            a=value["action"];payers.append(plan["identities"][a["payer"]]["address"])
            labels.append(a["label"]);points.append(token(a["expectedInput"]["outpoint"]))
            need(len(q["inputs"])==1 and q["inputs"][0]=={k:a["expectedInput"][k] for k in ("outpoint","utxoEntry")}
                 and q["feeSompi"]==q["maximumFeeSompi"]==SEND_FEE
                 and q["amountSompi"]==a["amountSompi"]
                 and q["from"]==plan["identities"][a["payer"]]["address"]
                 and q["to"]==plan["identities"][a["payee"]]["address"],"pending quote changed its original bounded source/action")
            need(all(q[k]<=maximum//2 for k in fields),"one pending ordinary send exceeds its reserved half-block planning budget")
            need((len(reviews)==1 and a["kind"]=="pool") or
                 (a["kind"]=="split" and a["payer"]==a["payee"] and a["group"] in {g["id"] for g in plan["groups"]}),
                 "parallel pending actions must be original independent holder splits")
            chosen.append(value)
            for k in fields:totals[k]+=q[k]
        need(len(set(payers))==len(set(points))==len(set(labels))==len(reviews),
             "pending actions repeat a payer, source input or plan label")
        policy=dict(schema="native-independent-ordinary-pending-batch-v1",maximumPendingTransactions=4,
            maxBlockMass=maximum,perTransactionMaximumFraction="1/2",sumPendingComponents=totals,
            sumIsNotSingleBlockAuthority=True,requiredWorkerHelper=PARALLEL_WORKER,requiredScopeHelper=PARALLEL_SCOPE,
            nativeTemplatePartitionRequired=True,allOrdinaryMustHaveTwoProofChildren=True,
            allPendingMustDrain=True,maximumSelectedChildren=plan["proofChildrenPerRound"],
            beforeBlue=plan["beforeBlue"],beforeDaa=plan["beforeDaa"])
    else:
        for value,q in zip(reviews,quotes,strict=True):
            prospective={k:totals[k]+q[k] for k in fields}
            if all(v<=maximum//2 for v in prospective.values()):chosen.append(value);totals=prospective
        need(chosen,"even one exact ordinary send exceeds the reserved half-block planning budget")
        policy=dict(maxBlockMass=maximum,sumComponents=totals,maximumPlannedFraction="1/2",actualTemplateAdmissionStillRequired=True)
    return chosen,policy

def validate_pending_review(ctx,plan,value):
    need(value["schema"]=="same-claim-ordinary-fee-round-review-v1"
         and value["receiptProducer"]==ref(Path(__file__).resolve())
         and value["allFourNativeQuote"] is True
         and value["signaturesCreated"]==value["transactionsSubmitted"]==0,
         "a fresh exact v3 unsigned review is required")
    actions=next_actions(plan,progress(plan))
    need([r["action"] for r in value["unsignedCandidates"]]==actions,
         "pending review changes original remaining actions or rolling inputs")
    chosen,policy=pending_mass_selection(plan,value["unsignedCandidates"])
    need(value["actions"]==chosen and value["nativeMassPlanning"]==policy,
         "reviewed pending selection or per-transaction mass policy changed")
    return policy

def review_round(ctx,plan,args):
    ids=check_plan(plan,ctx);state=progress(plan);actions=next_actions(plan,state)
    if not actions:return dict(state="physical-fee-coins-complete",accepted=state["accepted"])
    m,c=runtime(ctx,plan["runtimeHelper"]);before=held(ctx,m,c,empty=True);head=before["checkpoint"];bounded(head,plan)
    need(head["blue"]+plan["proofChildrenPerRound"]<plan["beforeBlue"],
         "fresh financial round lacks the complete selected proof-edge budget")
    index=len(list(Path(plan["run"]).glob("round-*")));out=Path(plan["run"])/f"round-{index:03d}"
    out.mkdir(mode=0o700);put(out/"before.json",before);reviews=[]
    with ctx.peers() as peers:
        for i,a in enumerate(actions):
            path=out/f"quote-{i}";path.mkdir(mode=0o700)
            q=quote(ctx,peers,head,ids[a["payer"]],ids[a["payee"]],a["amountSompi"],path,a["expectedInput"])
            reviews.append(dict(action=a,**q))
    chosen,mass_policy=pending_mass_selection(plan,reviews)
    exact(ctx,m,c,before,[])
    value=dict(schema="same-claim-ordinary-fee-round-review-v1",plan=plan["_ref"],context=ref(ctx.path),
        runtimeContext=ctx.c["runtimeContext"],source=head,before=ref(out/"before.json"),
        actions=chosen,unsignedCandidates=reviews,nativeMassPlanning=mass_policy,
        receiptProducer=ref(Path(__file__).resolve()),
        allFourNativeQuote=True,signaturesCreated=0,transactionsSubmitted=0)
    return dict(state="reviewed",review=ref(put(out/"review.json",value)))

def find_pending(peers,expected,head,ids):
    rows=pools(peers);byid={e["transaction"]["verboseData"]["transactionId"]:e["transaction"] for e in rows[0]}
    result=[]
    for item in expected:
        a=item["action"];q=read(check_ref(item["quote"]));txid=h64(item["native"]["txid"])
        need(txid in byid,"native submitted transaction is not present on all four peers")
        tx=byid[txid]
        need([token(i["previousOutpoint"]) for i in tx["inputs"]]==[token(q["inputs"][0]["outpoint"])]
             and [(o["value"],o["scriptPublicKey"]) for o in tx["outputs"]]==[(q["amountSompi"],ids[a["payee"]]["script"]),(q["changeSompi"],ids[a["payer"]]["script"])]
             and not tx["payload"] and tx["subnetworkId"]=="0"*40 and tx["gas"]==0,
             "actual pending ordinary transaction differs from exact native quote")
        result.append(dict(action=a,quote=item["quote"],transactionId=txid,
            transaction={k:tx[k] for k in WIRE},native=item["native"],
            expectedOutputs=[dict(address=ids[a["payee"]]["address"],amount=q["amountSompi"],script=ids[a["payee"]]["script"]),
                dict(address=ids[a["payer"]]["address"],amount=q["changeSompi"],script=ids[a["payer"]]["script"])]))
    need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"source moved before public pending receipt")
    return result,rows

def wait_pending(ctx,expected,head,ids):
    last=None
    for _ in range(24):
        with ctx.peers() as peers:
            need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),
                 "source moved while awaiting ordinary relay convergence")
            try:return find_pending(peers,expected,head,ids)
            except Exception as error:last=error
        time.sleep(0.25)
    raise RuntimeError("four-peer pending receipt did not converge: "+str(last))

def send_round(ctx,plan,args):
    ids=check_plan(plan,ctx);rv=read(check_ref(args.review));need(rv["plan"]==plan["_ref"] and rv["context"]==ref(ctx.path),"native round review context changed")
    out=Path(args.review["path"]).parent;need(not (out/"intent.json").exists(),"round already attempted; never automatically re-sign")
    pending_policy=validate_pending_review(ctx,plan,rv)
    m,c=runtime(ctx,plan["runtimeHelper"]);before=read(check_ref(rv["before"]));exact(ctx,m,c,before,[])
    bounded(rv["source"],plan)
    need(rv["source"]["blue"]+plan["proofChildrenPerRound"]<plan["beforeBlue"],"reviewed proof-edge budget exhausted")
    put(out/"intent.json",dict(plan=plan["_ref"],review=args.review,source=rv["source"],automaticResigning=False,
        receiptProducer=ref(Path(__file__).resolve()),nativeMassPlanning=pending_policy))
    submitted=[];failure=None
    try:
        for i,item in enumerate(rv["actions"]):
            a=item["action"];q=read(check_ref(item["quote"]))
            exact(ctx,m,c,before,[x["native"]["txid"] for x in submitted])
            path=out/f"native-{i}";path.mkdir(mode=0o700)
            argv=ctx.argv(ids[a["payer"]]["node"],"wallet","send","--to",ids[a["payee"]]["address"],
                "--amount",decimal(a["amountSompi"]),"--quote",check_ref(item["quote"]),"--key-stdin","--yes")
            answer=run_native(ctx,argv,path,ids[a["payer"]]["keyPath"])
            put(path/"answer.json",answer)
            need(answer["ok"] and not answer["dryRun"] and answer["from"]==q["from"] and answer["to"]==q["to"]
                 and answer["inputs"]==1 and answer["amountSompi"]==q["amountSompi"]
                 and answer["feeSompi"]==q["feeSompi"] and answer["changeSompi"]==q["changeSompi"],
                 "native send acknowledgment differs; inspect existing intent without re-signing")
            submitted.append(dict(action=a,quote=item["quote"],native=answer))
            wait_pending(ctx,submitted,rv["source"],ids)
    except BaseException as error:failure=error
    try:
        transactions,pending=wait_pending(ctx,submitted,rv["source"],ids)
        put(out/"pending-four-nodes.json",pending)
        if transactions:
            put(out/"submitted.json",dict(schema="same-claim-ordinary-fee-round-submitted-v1",plan=plan["_ref"],review=args.review,
                context=ref(ctx.path),source=rv["source"],transactions=transactions,
                pending=ref(out/"pending-four-nodes.json"),completeRequestedRound=len(transactions)==len(rv["actions"]),
                unresolvedNativeAttempts=len(list(out.glob("native-*/intent.json")))-len(submitted),
                selectedAcceptanceVerified=False,automaticResigning=False,
                receiptProducer=ref(Path(__file__).resolve()),nativeMassPlanning=pending_policy))
    except BaseException as read_error:
        put(out/"pending-read-failure.json",dict(type=type(read_error).__name__,message=str(read_error)))
        if failure is None:failure=read_error
    if failure:
        put(out/"failure.json",dict(type=type(failure).__name__,message=str(failure),
            possibleSubmission=True,automaticResigning=False,submittedPrefixRetained=(out/"submitted.json").exists()))
        raise RuntimeError("fee round stopped; retain native evidence and inspect/pace only the exact submitted bytes")
    return ref(out/"submitted.json")

def pacing_plan(ctx,plan,submission,scope,out):
    value=read(check_ref(submission));need(value["plan"]==plan["_ref"],"pacing submission belongs to another fee set")
    need((scope is not None)==(plan["pacingMode"]=="workers"),"explicit reviewed pacing mode changed")
    m,c=runtime(ctx,plan["runtimeHelper"]);now=held(ctx,m,c);need(now["checkpoint"]==value["source"],"pacing parent changed")
    ids=plan["identities"]
    addresses=sorted({ids[r["action"][party]]["address"] for r in value["transactions"] for party in ("payer","payee")})
    result=dict(schema="same-claim-native-worker-advance-plan-v1" if scope else "same-claim-current-normal-advance-plan-v1",purpose="ordinary finite fee coin preparation",
        runtimeContext=ctx.c["runtimeContext"],parent={k:now["checkpoint"][k] for k in ("block","blue","daa")},
        mode="transactions",children=16 if scope else 3,beforeBlue=plan["beforeBlue"],beforeDaa=plan["beforeDaa"],
        stopAtDaa=None,maxWallSeconds=1800,
        transactions=[dict(txid=r["transactionId"],kind="ordinary-fee-self-send" if r["action"]["kind"]=="split" else "ordinary-fee-allocation",
            feeSompi=SEND_FEE,publicEvidence=[submission,r["quote"]]) for r in value["transactions"]],
        addresses=addresses,boundsEvidence=[plan["_ref"],submission],queriesBefore=[],queriesEach=[],queriesAfter=[])
    if scope:
        check_ref(scope);result.update(workerScope=scope,minimumChildren=3)
    return ref(put(out,result))

def require_pacing_checkpoint(paced, runtime):
    """Compare the explicit worker9/runtime10 checkpoint contracts without rewriting either."""
    fields={"block","parent","blue","daa","genesis","params","schedule","palwCommitment","utxoCommitment"}
    need(type(paced) is dict and set(paced)==fields
         and type(runtime) is dict and set(runtime)==fields|{"parentStateRoot"},
         "pacing/runtime checkpoint field contract differs")
    for value in (paced,runtime):
        need(all(type(value[key]) is int and 0<=value[key]<2**64 for key in ("blue","daa")),
             "pacing/runtime checkpoint clocks must be native unsigned integers")
        for key in fields-{"blue","daa"}:
            width=64 if key in ("params","schedule") else 128
            need(type(value[key]) is str and re.fullmatch("[0-9a-f]{"+str(width)+"}",value[key]),
                 "pacing/runtime checkpoint hash field differs: "+key)
    need(type(runtime["parentStateRoot"]) is str
         and runtime["parentStateRoot"]==runtime["palwCommitment"],
         "native runtime state-carriage root differs from header commitment")
    need(all(paced[key]==runtime[key] for key in fields),
         "fresh native acceptance source differs from reviewed pacing proof")

def accept_round(ctx,plan,submission,pacing):
    ids=check_plan(plan,ctx);s=read(check_ref(submission));need(s["plan"]==plan["_ref"],"ordinary submission plan changed")
    need(s.get("unresolvedNativeAttempts",0)==0,"unknown native signing/submission attempt remains; manual reconciliation is required")
    pace=read(check_ref(pacing));check_ref(pace["helper"]);pp=read(check_ref(pace["plan"]))
    need(pp["parent"]=={k:s["source"][k] for k in ("block","blue","daa")}
         and {r["txid"] for r in pp["transactions"]}=={r["transactionId"] for r in s["transactions"]}
         and all(submission in r["publicEvidence"] and r["feeSompi"]==SEND_FEE for r in pp["transactions"]),
         "pacing proof belongs to another exact submitted fee round")
    need(pace["status"]=="PASS" and pace["completedRequestedTarget"]
         and pace["permitAbsent"] and pace["floorParentAbsent"],"ordinary acceptance/proof tail incomplete")
    if pp["schema"]=="same-claim-native-worker-advance-plan-v1":
        need(pace["proofTailComplete"],"mixed worker proof tail incomplete")
    else:
        need(pp["schema"]=="same-claim-current-normal-advance-plan-v1" and pace["afterAssertions"]=="PASS"
             and pace["selectedChildren"]>=3,"ordinary three-edge proof is incomplete")
    out=Path(submission["path"]).parent;need(not (out/"accepted.json").exists(),"round already has immutable selected acceptance")
    m,c=runtime(ctx,plan["runtimeHelper"]);now=held(ctx,m,c,empty=True);bounded(now["checkpoint"],plan)
    require_pacing_checkpoint(read(check_ref(pace["after"]))["checkpoint"],now["checkpoint"])
    transactions=[];public=[]
    with ctx.peers() as peers:
        for n,p in enumerate(peers,1):
            history=p.call("getVirtualChainFromBlock",dict(startHash=s["source"]["block"],includeAcceptedTransactionIds=True))
            need(not history["removedChainBlockHashes"],"ordinary fee source left selected chain")
            entries=[]
            for row in s["transactions"]:
                txid=row["transactionId"];accepting=[g["acceptingBlockHash"] for g in history["acceptedTransactionIds"] if txid in g["acceptedTransactionIds"]]
                need(len(accepting)==1,"fee transaction lacks exactly one native selected acceptance")
                outputs=[]
                for i,expected in enumerate(row["expectedOutputs"]):
                    coins=p.call("getUtxosByAddresses",dict(addresses=[expected["address"]]))["entries"]
                    actual=[coin for coin in coins if coin["outpoint"]==dict(transactionId=txid,index=i)]
                    need(len(actual)==1 and actual[0]["utxoEntry"]["amount"]==expected["amount"]
                         and actual[0]["utxoEntry"]["scriptPublicKey"]==expected["script"]
                         and not actual[0]["utxoEntry"]["isCoinbase"],"selected ordinary fee output differs")
                    outputs.append(actual[0])
                entries.append(dict(action=row["action"],transactionId=txid,acceptingBlock=accepting[0],outputs=outputs))
            public.append(dict(node=n,transactions=entries,history=history))
        transactions=same([p["transactions"] for p in public],"four selected fee acceptances/UTXOs differ")
    exact(ctx,m,c,now,[])
    result=put(out/"accepted.json",dict(schema="same-claim-ordinary-fee-round-accepted-v1",plan=plan["_ref"],
        submission=submission,pacing=pacing,source=s["source"],after=now["checkpoint"],transactions=transactions,
        publicEvidence=ref(put(out/"selected-four-nodes.json",public)),verifiedFourNodes=True,privateBytesRecorded=False,
        receiptProducer=ref(Path(__file__).resolve()),
        checkpointComparison=dict(schema="native-worker9-runtime10-checkpoint-v1",
            pacingAfter=pace["after"],paced=read(check_ref(pace["after"]))["checkpoint"],runtime=now["checkpoint"],
            allNineSharedFieldsEqual=True,nativeParentStateRootMatchesHeaderCommitment=True)))
    # The actual leaf inputs become protected immediately; ordinary pool/change remains explicitly unassigned.
    leaf_points=[token(r["outputs"][0]["outpoint"]) for r in transactions if r["action"]["kind"]!="pool"]
    put(HOME_DIR/"allocated"/(plan["label"]+"-"+out.name+".json"),
        dict(plan=plan["_ref"],accepted=ref(result),outpoints=leaf_points,packetNamesAssigned=False))
    return ref(result)

def physical(ctx,plan,out):
    check_plan(plan,ctx);state=progress(plan);need(not next_actions(plan,state),"physical fee set is incomplete")
    need(len(state["leaves"])==plan["physicalCoinCount"],"wrong number of unique physical fee coins")
    points=[token(r["coin"]["outpoint"]) for r in state["leaves"]];need(len(set(points))==len(points),"physical fee coins overlap")
    m,c=runtime(ctx,plan["runtimeHelper"]);now=held(ctx,m,c);head=now["checkpoint"]
    with ctx.peers() as peers:
        for row in state["leaves"]:
            coin=row["coin"]
            need(all(coin in p.call("getUtxosByAddresses",dict(addresses=[coin["address"]]))["entries"] for p in peers),
                "a freshly allocated physical fee coin has already been spent")
        pending=pools(peers)
        used={token(i["previousOutpoint"]) for e in pending[0] for i in e["transaction"]["inputs"]}
        need(not used.intersection(points),"fresh physical fee coin already has pending use")
    exact(ctx,m,c,now)
    result=dict(schema="same-claim-physical-fee-coins-v1",plan=plan["_ref"],genesis=ctx.genesis,kind=plan["kind"],
        number=plan["number"],source=head,coins=state["leaves"],acceptedRounds=state["accepted"],
        ordinaryFeesSompi=SEND_FEE*sum(len(read(check_ref(a))["transactions"]) for a in state["accepted"]),
        allocatedFloatSompi=plan["plannedAllocatedSompi"],unassignedPoolChanges=state["tails"],treasuryChange=state["treasury"],
        assignmentsCreated=0,packetNamesAssigned=False,allFourNativeSelectedAcceptance=True)
    return ref(put(out,result))

def checked_physical(plan,physical_ref):
    receipt=read(check_ref(physical_ref));state=progress(plan)
    need(receipt["schema"]=="same-claim-physical-fee-coins-v1" and receipt["plan"]==plan["_ref"]
         and receipt["coins"]==state["leaves"] and receipt["acceptedRounds"]==state["accepted"]
         and not next_actions(plan,state) and receipt["allFourNativeSelectedAcceptance"],
         "physical fee receipt differs from the immutable selected funding history")
    return receipt

def bind_cohort(ctx,plan,physical_ref,out):
    receipt=checked_physical(plan,physical_ref);need(plan["kind"]=="cohort","actual cohort physical receipt required")
    with ctx.peers() as peers:
        snap,rows=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"]
        cal,provenance=successor_calendar(ctx,peers,rows,head,snap["calendar"]);holder_routes(ctx,rows,cal)
        need(cal["epoch"]==plan["number"],"physical cohort label differs from actual selected successor")
        need(head["blue"]<min(r["blue"][0] for r in cal["rounds"]),"KEY06/HCR fee routing missed the native preparation boundary")
        by_node={}
        for n,count in COUNTS.items():
            items=sorted([r for r in receipt["coins"] if r["action"]["group"]=="holder"+str(n)],key=lambda r:r["action"]["ordinal"])
            need(len(items)==count,"physical holder fee count differs")
            by_node[str(n)]=[dict(coin=r["coin"],sourceEvidence=r["sourceEvidence"]) for r in items]
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"source moved during actual KEY06/HCR binding")
    return ref(put(out,dict(schema="same-claim-cohort-funding-receipt-v1",genesis=ctx.genesis,assignment=cal["assignment"],
        assignmentMode="selected-successor",byNode=by_node,physicalReceipt=physical_ref,source=head,
        actualKey06HcrProvenance=provenance,packetNamesAssignedOnlyByNativeStageHelper=True)))

def bind_attempt(ctx,plan,physical_ref,slot,out):
    receipt=checked_physical(plan,physical_ref);need(plan["kind"]=="attempt","actual attempt physical receipt required")
    rows=receipt["coins"]
    group=lambda name:sorted([r for r in rows if r["action"]["group"]==name],key=lambda r:r["action"].get("ordinal",0))
    def fee(row,payer,cap=5000000):
        return dict(coin=row["coin"],payerSeed=plan["identities"][payer]["keyPath"],feeCap=cap,sourceEvidence=row["sourceEvidence"])
    owner=iter(group("owner"));worker=iter(group("worker"));fees={}
    for name,count in [("registrationAndProgram",2),("original",3),("supplierPublication",1)]:
        fees[name]=[fee(next(owner),"owner") for _ in range(count)]
    enrollment=[fee(next(owner),"owner") for _ in range(3)]
    for name,count in [("panelPayeeDirections",3),("selectedReplayAndResponsibility",3),("final",3),("award",3)]:
        fees[name]=[fee(next(worker),"worker") for _ in range(count)]
    gc2={r["action"]["name"]:fee(r,"gc2",700000 if r["action"]["name"]=="ordinaryC1" else 5000000) for r in group("gc2")}
    source=read(EV/"attempt_funding.template.json")["supplier"]
    supplier=dict(bond=source["bond"],ownerKeyPath=source["ownerKeyPath"],
        responseCoins=[fee(r,"supplier",cap) for r,cap in zip(group("supplier"),(650000,325000))])
    need(type(slot) is int and 0<=slot<2**64,"explicit native EXEC slot is required")
    return ref(put(out,dict(schema="actual-selected-attempt-funding-receipt-v1",attempt=plan["number"],
        genesis=ctx.genesis,slot=slot,fees=fees,panelEnrollment=enrollment,gc2=gc2,supplier=supplier,
        sourceEvidence=physical_ref,noWorkSignatureOrClaimChosen=True)))

def execute_batch(ctx,plan,args):
    check_plan(plan,ctx)
    need(args.execute and 1<=args.rounds<=64 and args.pacing_mode==plan["pacingMode"],"explicit bounded root execution with the reviewed pacing mode required")
    worker=dict(path=str(args.pacing_helper.resolve()),sha256=args.pacing_helper_sha256)
    need(Path(worker["path"]).parent==EV,"explicit reviewed EV pacing helper required");check_ref(worker)
    scope_helper=None
    if args.pacing_mode=="workers":
        need(args.scope_helper is not None and args.scope_helper_sha256,"explicit current-cohort worker scope helper required")
        scope_helper=dict(path=str(args.scope_helper.resolve()),sha256=args.scope_helper_sha256)
        need(Path(scope_helper["path"]).parent==EV,"explicit reviewed EV worker scope helper required");check_ref(scope_helper)
    if plan["kind"]=="cohort" and plan["pacingMode"]=="workers":
        need(worker==PARALLEL_WORKER and scope_helper==PARALLEL_SCOPE,
             "parallel pending mode requires the exact reviewed v8 mixed worker pacer and v6 scope")
    audit_dir=Path(args.out);need(audit_dir.is_relative_to(EV) and not audit_dir.exists(),"new batch evidence directory required")
    audit_dir.mkdir(mode=0o700,parents=True)
    put(audit_dir/"intent.json",dict(plan=plan["_ref"],context=ref(ctx.path),rounds=args.rounds,
        pacingMode=args.pacing_mode,workerHelper=worker,scopeHelper=scope_helper,automaticResigning=False,
        receiptProducer=ref(Path(__file__).resolve())))
    completed=[];start=time.monotonic()
    for number in range(args.rounds):
        need(time.monotonic()-start<7200,"finite fee coordinator wall bound reached")
        review=review_round(ctx,plan,args)
        if review["state"]=="physical-fee-coins-complete":break
        path=audit_dir/f"round-{number:02d}";path.mkdir(mode=0o700)
        label=audit_dir.name+"-round-"+str(number).zfill(2)
        scope_dir=EV/(label+"-scope");review_dir=EV/(label+"-pace-review");run_dir=EV/(label+"-pace")
        need(not any(v.exists() for v in (scope_dir,review_dir,run_dir)),"retained partial native pacing path exists")
        scope=None
        if scope_helper:
            command=[sys.executable,"-B",str(check_ref(scope_helper)),"--runtime-context",ctx.c["runtimeContext"]["path"],
                "--runtime-context-sha256",ctx.c["runtimeContext"]["sha256"],"--cohort-config",str(ctx.path),
                "--before-blue",str(plan["beforeBlue"]),"--before-daa",str(plan["beforeDaa"]),"--out",str(scope_dir)]
            result=subprocess.run(command,capture_output=True,timeout=300)
            put(path/"scope-result.json",dict(argv=command,exit=result.returncode,stdout=result.stdout.decode(),stderr=result.stderr.decode()))
            need(result.returncode==0,"native worker scope preflight stopped before this round was signed")
            scope=ref(scope_dir/"worker-scope.json")
        submission=send_round(ctx,plan,argparse.Namespace(review=review["review"]))
        pp=pacing_plan(ctx,plan,submission,scope,path/"pacing-plan.json")

        for mode,dest,extra in [("review",review_dir,[]),("execute",run_dir,["--review",str(review_dir/"review.json"),"--review-sha256",None])]:
            if mode=="execute":extra[-1]=ref(review_dir/"review.json")["sha256"]
            argv=[sys.executable,"-B",str(check_ref(worker)),mode,"--plan",pp["path"],"--plan-sha256",pp["sha256"],*extra,"--out",str(dest)]
            result=subprocess.run(argv,capture_output=True)
            put(path/(mode+"-result.json"),dict(argv=argv,exit=result.returncode,stdout=result.stdout.decode(),stderr=result.stderr.decode()))
            need(result.returncode==0,"ordinary worker pacing stopped; retain existing pending/selected evidence without re-signing")
        accepted=accept_round(ctx,plan,submission,ref(run_dir/"operation.json"));completed.append(accepted)
    return ref(put(audit_dir/"completed.json",dict(plan=plan["_ref"],accepted=completed,
        physicalComplete=not next_actions(plan,progress(plan)),automaticResigning=False,
        receiptProducer=ref(Path(__file__).resolve()))))

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--cohort-config",type=Path,required=True)
    s=p.add_subparsers(dest="action",required=True)
    a=s.add_parser("prepare");a.add_argument("--kind",choices=("cohort","attempt"),required=True);a.add_argument("--number",type=int,required=True)
    a.add_argument("--runtime-helper",type=Path,required=True);a.add_argument("--runtime-helper-sha256",required=True);a.add_argument("--maximum-cohort-float-sompi",type=int)
    a.add_argument("--before-blue",type=int,required=True);a.add_argument("--before-daa",type=int,required=True);a.add_argument("--pacing-mode",choices=("workers","ordinary"),required=True);a.add_argument("--out",type=Path,required=True)
    for name in ("review-round","send-round","pacing-plan","accept-round","physical","bind-cohort","bind-attempt","execute"):
        a=s.add_parser(name);a.add_argument("--plan",type=Path,required=True);a.add_argument("--plan-sha256",required=True)
        if name=="send-round":a.add_argument("--review",type=Path,required=True);a.add_argument("--review-sha256",required=True);a.add_argument("--execute",action="store_true")
        if name in ("pacing-plan","accept-round"):
            a.add_argument("--submission",type=Path,required=True);a.add_argument("--submission-sha256",required=True)
        if name=="pacing-plan":a.add_argument("--worker-scope",type=Path);a.add_argument("--worker-scope-sha256")
        if name=="accept-round":a.add_argument("--pacing",type=Path,required=True);a.add_argument("--pacing-sha256",required=True)
        if name in ("bind-cohort","bind-attempt"):
            a.add_argument("--physical",type=Path,required=True);a.add_argument("--physical-sha256",required=True)
        if name=="bind-attempt":a.add_argument("--slot",type=int,required=True)
        if name in ("physical","bind-cohort","bind-attempt","pacing-plan","execute"):a.add_argument("--out",type=Path,required=True)
        if name=="execute":
            a.add_argument("--rounds",type=int,required=True);a.add_argument("--pacing-mode",choices=("workers","ordinary"),required=True)
            a.add_argument("--pacing-helper",type=Path,required=True);a.add_argument("--pacing-helper-sha256",required=True)
            a.add_argument("--scope-helper",type=Path);a.add_argument("--scope-helper-sha256");a.add_argument("--execute",action="store_true")
    args=p.parse_args();os.umask(0o077);ctx=CohortContext(args.cohort_config)
    need(sys.platform=="darwin" and sys.version_info>=(3,11),"authorized Mac Python3.11+ required")
    need(ref(PLAN_FILE)["sha256"]==PLAN_SHA,"adopted finite420P plan changed")
    if args.action=="prepare":result=prepare(ctx,args)
    else:
        item=dict(path=str(args.plan.resolve()),sha256=args.plan_sha256);plan=read(check_ref(item));plan["_ref"]=item;check_plan(plan,ctx)
        if args.action=="review-round":result=review_round(ctx,plan,args)
        elif args.action=="send-round":
            need(args.execute,"--execute is required for this one reviewed financial round")
            result=send_round(ctx,plan,argparse.Namespace(review=dict(path=str(args.review.resolve()),sha256=args.review_sha256)))
        elif args.action=="pacing-plan":result=pacing_plan(ctx,plan,dict(path=str(args.submission.resolve()),sha256=args.submission_sha256),dict(path=str(args.worker_scope.resolve()),sha256=args.worker_scope_sha256) if args.worker_scope else None,args.out)
        elif args.action=="accept-round":result=accept_round(ctx,plan,dict(path=str(args.submission.resolve()),sha256=args.submission_sha256),dict(path=str(args.pacing.resolve()),sha256=args.pacing_sha256))
        elif args.action=="physical":result=physical(ctx,plan,args.out)
        elif args.action=="bind-cohort":result=bind_cohort(ctx,plan,dict(path=str(args.physical.resolve()),sha256=args.physical_sha256),args.out)
        elif args.action=="bind-attempt":result=bind_attempt(ctx,plan,dict(path=str(args.physical.resolve()),sha256=args.physical_sha256),args.slot,args.out)
        else:result=execute_batch(ctx,plan,args)
    print(json.dumps(result,indent=2))
if __name__=="__main__":main()
