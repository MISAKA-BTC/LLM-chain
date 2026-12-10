#!/usr/bin/env python3
"""Resumable normal eight-retirement/four-owner replacement adapter.
Root must use --execute for a single native mutation. No block production,
withdrawal, old-grant editing, or automatic retry occurs here.
"""
from __future__ import annotations
import argparse, contextlib, hashlib, importlib.util, json, os, re, stat, subprocess, sys, time
from pathlib import Path
from same_claim_orchestrator import EV, ROOT, FLEET, P, need, read, put, ref, check_ref, same, token, read_bonds, event
from same_claim_cohorts import CohortContext
from retirement_source_preflight import PLAN_SHA, plan_file, identities, protected_points, public_inventory, decimal, MODEL, preserved_responsibility_rows
from collect_retirement_public_aux_v1 import current_rows

TREASURY=FLEET/"node-1/keys/treasury.seed"
RPCS=["127.0.0.1:"+str(p) for p in range(38130,38134)]
FEE_MAX=5000000
ORDINARY_RETIRE_FLOAT=100000000

def output_dir(path):
    p=Path(path).resolve();need(p.is_relative_to(EV) and not p.exists(),"new evidence directory required")
    p.mkdir(mode=0o700,parents=True);return p

def json_output(raw):
    try:return json.loads(raw)
    except Exception:pass
    for line in reversed(raw.splitlines()):
        try:return json.loads(line)
        except Exception:pass
    raise RuntimeError("native command did not return JSON")

def secret_input(path):
    p=Path(path);s=p.lstat()
    need(p.is_file() and not p.is_symlink() and stat.S_IMODE(s.st_mode)==0o600,"owner seed metadata differs")
    raw=p.read_bytes()
    if len(raw)==32:return raw.hex().encode()+b"\n"
    stripped=raw.strip()
    need(len(stripped)==64,"native owner seed must be raw32 or hex32")
    decoded=bytes.fromhex(stripped.decode());need(len(decoded)==32,"bad owner seed")
    return decoded.hex().encode()+b"\n"

def redact(raw,secret):
    text=raw.decode(errors="replace");count=0
    if secret:
        text,count=re.subn(re.escape(secret.decode().strip()),"[REDACTED PRIVATE SEED]",text,flags=re.IGNORECASE)
    return text,count

def run_native(ctx,argv,out,seed=None,timeout=180):
    put(out/"intent.json",dict(argv=argv,cli=ref(ctx.cli),seedPath=str(seed) if seed else None,
        privateBytesRecorded=False,automaticRetry=False,selectedAcceptanceVerified=False))
    private=secret_input(seed) if seed else None
    try:
        result=subprocess.run(argv,input=private,capture_output=True,timeout=timeout,
            env={k:v for k,v in os.environ.items() if not k.startswith("MISAKA_")})
        stdout,n=redact(result.stdout,private);stderr,m=redact(result.stderr,private)
        put(out/"native-result.json",dict(exit=result.returncode,stdout=stdout,stderr=stderr,
            privateInputRedactionEnabled=private is not None,redactions=n+m,privateBytesRecorded=False))
        need(result.returncode==0,"native command failed; inspect retained result, never automatically re-sign")
        return json_output(stdout)
    except subprocess.TimeoutExpired as e:
        stdout,n=redact(e.stdout or b"",private);stderr,m=redact(e.stderr or b"",private)
        put(out/"native-timeout.json",dict(stdout=stdout,stderr=stderr,redactions=n+m,
            privateBytesRecorded=False,transactionMayHaveBeenSubmitted=True,automaticRetry=False))
        raise RuntimeError("native command timed out; inspect current chain and retained mempool before any retry")

def current(ctx,peers,plan,empty=True):
    need(not (FLEET/"variable-clock/heartbeat-permit.json").exists() and not (FLEET/"variable-clock/floor-parent").exists(),"normal replacement requires a held controller without an advance permit")
    snap,rows=ctx.snapshot(peers,True);h=snap["fleet"]["checkpoint"];cal=snap["calendar"]
    need(h["blue"]<plan["chain"]["retirementDeadlineExclusiveBlue"],"normal replacement deadline reached")
    need(cal["epoch"]==5 and cal["rounds"][2]["blue"][0]==5750,"retained original replacement calendar differs")
    role=bytes.fromhex(cal["rounds"][2]["round"])
    need(b"TB1CRF01"+role not in rows and b"TB1CRA01"+role not in rows,"next ROLE is already frozen/selected")
    if empty:
        need(all(not p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"]
                 for p in peers),"new operation requires empty four-node mempools")
    bonds=same([read_bonds(p,h) for p in peers],"four registered Bond collections differ")
    return h,bonds

def exact_parent(ctx,peers,expected,plan,empty=True):
    h,b=current(ctx,peers,plan,empty)
    need(h==expected,"reviewed source changed; prepare a fresh unsigned review")
    return h,b

def all_retired(ctx,peers,plan,bonds):
    result=[]
    for r in plan["retirements"]:
        point=token(r["bond"]);v=bonds[point]
        need(v["status"]=="retiring" and v["operatorId"]==r["registeredOperator"],"old future-work eligibility has not retired")
        response=same([p.call("getPalwBondDetail",dict(bond=point)) for p in peers],"four retirement views differ")
        need(response["available"] and response["found"],"retired Bond unavailable")
        detail=json.loads(response["viewJson"])
        need(detail["status"]=="retiring" and detail["retiringSinceDaa"] is not None,"native retirement fold incomplete")
        result.append(dict(bond=point,registeredOwnerPublicKeySha256=v["ownerPublicKeySha256"],native=detail))
    return result

def keys(ctx,plan,args):
    runtime_context=ctx.c.get("runtimeContext")
    need(isinstance(runtime_context,dict) and set(runtime_context)=={"path","sha256"},
         "exact prior typed runtime context is required before replacement key generation")
    check_ref(runtime_context)
    out=output_dir(args.out)
    with ctx.peers() as peers:
        head,bonds=current(ctx,peers,plan,empty=False);retired=all_retired(ctx,peers,plan,bonds)
        need(len([b for b in bonds.values() if b["status"]=="active"])==4,"expected four preserved Active genesis owners before replacement")
        pending_before=[dict(node=n,mempool=p.call("getMempoolEntries",
            dict(includeOrphanPool=True,filterTransactionPool=False))) for n,p in enumerate(peers,1)]
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"key metadata source moved")
    put(out/"pending-before.json",pending_before)
    commands=[]
    for owner in plan["newOwners"]:
        path=Path(owner["replacementSeedProposedPath"])
        need(not path.exists() and not path.is_symlink(),"replacement key already exists; retain it and inspect its public receipt")
        commands.append(dict(owner=owner["existingOwnerNumber"],path=str(path),
            argv=[str(ctx.cli),"--network","devnet-1","--output","json","key","gen","--out",str(path)]))
    put(out/"review.json",dict(schema="same-claim-four-replacement-key-review-v1",context=ref(ctx.path),
        planSha256=PLAN_SHA,runtimeContext=runtime_context,source=head,retired=retired,commands=commands,
        pendingBefore=ref(out/"pending-before.json"),pendingAuthorizedByKeyGeneration=False,privateKeysRead=0))
    if not args.execute:return dict(state="prepared-only",review=ref(out/"review.json"))
    rows=[]
    for command,owner in zip(commands,plan["newOwners"]):
        with ctx.peers() as peers:exact_parent(ctx,peers,head,plan,empty=False)
        native=subprocess.run(command["argv"],capture_output=True,timeout=60)
        # Native keygen returns only address/path. Never persist unrecognized raw output.
        need(native.returncode==0,"native key generation failed; retain any created key and inspect before retry")
        made=json_output(native.stdout);path=Path(command["path"])
        need(made["ok"] and made["file"]==str(path) and path.is_file() and not path.is_symlink()
             and stat.S_IMODE(path.stat().st_mode)==0o600 and path.stat().st_size==64,"native generated key metadata differs")
        pub_argv=[str(ctx.cli),"--network","devnet-1","--output","json","key","pubkey","--key-file",str(path)]
        pubrun=subprocess.run(pub_argv,capture_output=True,timeout=60)
        need(pubrun.returncode==0,"native public key read failed; preserve generated key")
        pub=json_output(pubrun.stdout)
        need(pub["ok"] and pub["public_key_bytes"]==2592 and pub["address"]==made["address"],"native key/address mismatch")
        public=bytes.fromhex(pub["public_key"]);keysha=hashlib.sha256(public).hexdigest()
        need(keysha not in {r["ownerPublicKeySha256"] for r in bonds.values()},"fresh owner repeats permanent registered key")
        row=dict(existingOwnerNumber=owner["existingOwnerNumber"],node=owner["node"],
            seedPath=str(path),publicKeyHex=pub["public_key"],publicKeySha256=keysha,address=pub["address"],
            addressPayload=pub["address_payload"],operatorId=pub["validator_id"],replaces=owner["replaces"],
            collateralSompi=owner["collateralSompi"],roles=owner["roles"],
            generationCommand=command["argv"],publicCommand=pub_argv,seedMode="0600",seedBytes=64,
            nativeKeygen=True,seedSha256=hashlib.sha256(path.read_bytes()).hexdigest(),privateBytesRecorded=False)
        put(out/f"owner-{row['existingOwnerNumber']}.json",row);rows.append(row)
    need(len({r["publicKeySha256"] for r in rows})==4 and len({r["operatorId"] for r in rows})==4,"replacement keys are not distinct")
    with ctx.peers() as peers:
        exact_parent(ctx,peers,head,plan,empty=False)
        pending_after=[dict(node=n,mempool=p.call("getMempoolEntries",
            dict(includeOrphanPool=True,filterTransactionPool=False))) for n,p in enumerate(peers,1)]
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"key metadata source moved")
    put(out/"pending-after.json",pending_after)
    return ref(put(out/"keys.json",dict(schema="same-claim-four-replacement-keys-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),runtimeContext=runtime_context,source=head,retired=retired,owners=rows,
        pendingBefore=ref(out/"pending-before.json"),pendingAfter=ref(out/"pending-after.json"),
        selectedParentUnchanged=True,pendingAuthorizedByKeyGeneration=False,privateBytesRecorded=False)))

def load_keys(path,plan):
    p=Path(path);v=read(p)
    need(v["schema"]=="same-claim-four-replacement-keys-v1" and v["planSha256"]==PLAN_SHA
         and [x["existingOwnerNumber"] for x in v["owners"]]==[0,1,2,3],"unknown replacement identity receipt")
    need(isinstance(v.get("runtimeContext"),dict),"replacement key runtime lineage is missing")
    check_ref(v["runtimeContext"])
    for r,expected in zip(v["owners"],plan["newOwners"]):
        need(r["seedPath"]==expected["replacementSeedProposedPath"] and r["replaces"]==expected["replaces"]
             and r["collateralSompi"]==expected["collateralSompi"],"replacement mapping changed")
        need(hashlib.sha256(bytes.fromhex(r["publicKeyHex"])).hexdigest()==r["publicKeySha256"],"public identity digest differs")
    return v

def treasury(plan):
    v=read(EV/"panel_and_series_funding_plan.json")["observedFourNodeState"][0]["treasuryTail"]
    return v["address"],v["utxoEntry"]["scriptPublicKey"]

def quote_transfer(ctx,plan,args):
    out=output_dir(args.out);payer,spk=treasury(plan)
    if args.retire_order is not None:
        row=next(r for r in identities(plan) if r["order"]==args.retire_order)
        recipient=row["ownerAddress"];amount=ORDINARY_RETIRE_FLOAT if args.retire_order<=4 else 1000000000
        need(args.retire_order<=5,"finite float authorization covers four ordinary owners and old genesis0")
        purpose=dict(kind="ordinary-retirement-fee-float",order=args.retire_order,ownerAddress=recipient,amountSompi=amount)
    else:
        keydoc=load_keys(args.keys,plan);row=keydoc["owners"][args.owner]
        need(args.owner in (1,2,3),"owner0 initial funding already exists; use its exact typed repair")
        recipient=row["address"];amount=row["collateralSompi"]+REGISTRATION_FLOAT
        purpose=dict(kind="replacement-collateral-and-registration-fee",owner=args.owner,keys=ref(args.keys),
                     ownerAddress=recipient,amountSompi=amount,collateralSompi=row["collateralSompi"],
                     returnableRegistrationFloatSompi=REGISTRATION_FLOAT,maximumFeeSompi=FEE_MAX)
    with ctx.peers() as peers:
        head,bonds=current(ctx,peers,plan)
        if purpose["kind"].startswith("replacement"):all_retired(ctx,peers,plan,bonds)
        if args.retire_order==5:
            for p in peers:
                existing=p.call("getUtxosByAddresses",dict(addresses=[recipient]))["entries"]
                need(all(c["utxoEntry"]["amount"]<amount for c in existing if token(c["outpoint"]) not in bonds),
                     "fresh genesis0 retirement float would not be the unique largest ordinary owner output")
        protected,protection=protected_points(args.extra_protected)
        values=[]
        for n in range(1,5):
            qp=out/f"node-{n}.quote.json"
            reply=ctx.query(n,"wallet","quote-send","--from",payer,"--to",recipient,"--amount",decimal(amount),
                "--maximum-fee-sompi",FEE_MAX,"--out",qp)
            need(reply["ok"] and reply["unsigned"] and reply["withinLimits"] and
                 reply["privateKeysRead"]==reply["signaturesCreated"]==reply["transactionsSubmitted"]==0,"unsigned treasury quote failed")
            values.append(dict(node=n,quote=read(qp),reply=reply,path=ref(qp)))
        q=same([x["quote"] for x in values],"four native treasury quotes differ")
        need(q["checkpoint"]==head["block"] and q["genesis"]==ctx.genesis and q["amountSompi"]==amount
             and q["from"]==payer and q["to"]==recipient and len(q["inputs"])==1 and 0<q["feeSompi"]<=FEE_MAX,
             "treasury quote exceeds exact reviewed one-input transfer")
        repair_quote(q,head,payer,recipient,spk,amount)
        coin=q["inputs"][0];point=token(coin["outpoint"])
        need(point not in protected and point not in bonds and not coin["utxoEntry"]["isCoinbase"]
             and coin["utxoEntry"]["scriptPublicKey"]==spk,"treasury quote chose protected or nonordinary funding")
        exact_parent(ctx,peers,head,plan)
    return ref(put(out/"transfer-review.json",dict(schema="same-claim-replacement-transfer-review-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),source=head,purpose=purpose,quote=values[0]["path"],allFourQuotes=values,
        protectedSources=protection,treasuryKeyPath=str(TREASURY),receiptProducer=ref(Path(__file__).resolve()),
        maximumFeeSompi=FEE_MAX,privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))

def quote_doc(ctx,path,schema):
    p=Path(path);v=read(p)
    need(v["schema"]==schema and v["planSha256"]==PLAN_SHA and v["context"]==ref(ctx.path),"review context or plan changed")
    return p,v

def pending(ctx,peers,head,expected_inputs,expected_outputs,txid=None):
    values=[]
    for n,p in enumerate(peers,1):
        mem=p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"]
        need(len(mem)==1,"exactly one reviewed transaction must be pending")
        t=mem[0]["transaction"];identifier=t["verboseData"]["transactionId"]
        need(txid is None or txid==identifier,"native pending transaction differs")
        need([token(i["previousOutpoint"]) for i in t["inputs"]]==expected_inputs,"native signed inputs differ")
        need([(o["value"],o["scriptPublicKey"]) for o in t["outputs"]]==expected_outputs,"native signed outputs differ")
        need(p.call("getBlockDagInfo")["sink"]==head["block"],"selected source changed before pending review")
        values.append(dict(node=n,transactionId=identifier,transaction=t))
    same([r["transactionId"] for r in values],"four pending transaction ids differ")
    wire=lambda t:{k:t[k] for k in ("version","inputs","outputs","lockTime","subnetworkId","gas","payload","mass")}
    same([wire(r["transaction"]) for r in values],"four pending transaction bodies differ")
    return values

def run_transfer(ctx,plan,args):
    _,review=quote_doc(ctx,args.review,"same-claim-replacement-transfer-review-v1")
    if review['purpose']['kind']=='registration-storage-float-topup':validate_topup_before_send(ctx,plan,review)
    q=read(check_ref(review["quote"]));out=output_dir(args.out)
    argv=ctx.argv(1,"wallet","send","--key-stdin","--to",q["to"],"--amount",decimal(q["amountSompi"]),
                  "--quote",check_ref(review["quote"]),"--yes")
    with ctx.peers() as peers:exact_parent(ctx,peers,review["source"],plan)
    put(out/"review.json",dict(sourceReview=ref(args.review),argv=argv,executeFlag=args.execute))
    if not args.execute:return dict(state="prepared-only",review=ref(out/"review.json"))
    answer=run_native(ctx,argv,out,TREASURY);put(out/"native-answer.json",answer)
    input_=q["inputs"][0];payer_script=input_["utxoEntry"]["scriptPublicKey"]
    keyfile=review["purpose"].get("keys")
    if keyfile:
        target=load_keys(check_ref(keyfile),plan)["owners"][review["purpose"]["owner"]]
        payee_script="000076c440"+target["addressPayload"]+"88a6"
    else:
        r=next(r for r in identities(plan) if r["order"]==review["purpose"]["order"])
        payload=hashlib.blake2b(bytes.fromhex(r["ownerPublicKeyHex"]),key=b"kaspa-pq-v2/address/mldsa87").hexdigest()
        payee_script="000076c440"+payload+"88a6"
    with ctx.peers() as peers:
        rows=pending(ctx,peers,review["source"],[token(input_["outpoint"])],
                     [(q["amountSompi"],payee_script),(q["changeSompi"],payer_script)])
    if review['purpose']['kind']=='registration-storage-float-topup':ordinary_pending(rows)
    txid=rows[0]["transactionId"];put(out/"pending-four-nodes.json",rows)
    return ref(put(out/"submitted.json",dict(schema="same-claim-replacement-transfer-submitted-v1",
        planSha256=PLAN_SHA,context=ref(ctx.path),review=ref(args.review),source=review["source"],
        transactionId=txid,payeeOutpoint=dict(transactionId=txid,index=0),
        changeOutpoint=dict(transactionId=txid,index=1),expectedOutputs=[dict(address=q["to"],amount=q["amountSompi"],script=payee_script),
            dict(address=q["from"],amount=q["changeSompi"],script=payer_script)],
        pending=ref(out/"pending-four-nodes.json"),selectedAcceptanceVerified=False)))

def acceptance(ctx,submission,out):
    need(submission["context"]==ref(ctx.path) and submission["planSha256"]==PLAN_SHA,"submission context differs")
    path=output_dir(out);txid=submission["transactionId"];observed=[];lifecycle=None
    with ctx.peers() as peers:
        snap=ctx.snapshot(peers);h=snap["fleet"]["checkpoint"]
        for n,p in enumerate(peers,1):
            history=p.call("getVirtualChainFromBlock",dict(startHash=submission["source"]["block"],includeAcceptedTransactionIds=True))
            need(not history["removedChainBlockHashes"],"mutation source left selected chain")
            accepting=[g["acceptingBlockHash"] for g in history["acceptedTransactionIds"] if txid in g["acceptedTransactionIds"]]
            need(len(accepting)==1,"native transaction not accepted exactly once")
            received=[]
            for index,e in enumerate(submission["expectedOutputs"]):
                coins=p.call("getUtxosByAddresses",dict(addresses=[e["address"]]))["entries"]
                chosen=[c for c in coins if c["outpoint"]==dict(transactionId=txid,index=index)]
                need(len(chosen)==1 and chosen[0]["utxoEntry"]["amount"]==e["amount"]
                     and chosen[0]["utxoEntry"]["scriptPublicKey"]==e["script"]
                     and not chosen[0]["utxoEntry"]["isCoinbase"],"accepted ordinary output differs")
                received.append(chosen[0])
            observed.append(dict(node=n,acceptingBlock=accepting[0],outputs=received))
        same([x["acceptingBlock"] for x in observed],"four accepting blocks differ")
        same([x["outputs"] for x in observed],"four accepted outputs differ")
        if submission["schema"]=="same-claim-retirement-submitted-v1":
            pre=read(check_ref(submission["preflight"]));inventory=read(check_ref(pre["inventory"]))
            prior=next(e for e in inventory["entries"] if e["currentDetail"]["bond"]==submission["bond"])
            registry=same([read_bonds(p,h) for p in peers],"four postretirement Bond proofs differ")
            now=registry[submission["bond"]];old=prior["committedBond"]
            need(now["status"]=="retiring" and all(now[k]==old[k] for k in
                ("ownerPublicKeyHex","ownerPublicKeySha256","operatorId","collateralSompi","slashedSompi")),
                "retirement changed ownership/collateral or did not fold")
            details=same([p.call("getPalwBondDetail",dict(bond=submission["bond"])) for p in peers],"four native retirement statuses differ")
            need(details["available"] and details["found"],"retired Bond native detail unavailable")
            detail=json.loads(details["viewJson"])
            need(detail["status"]=="retiring" and detail["retiringSinceDaa"] is not None
                 and detail["collateralSompi"]==old["collateralSompi"],"native Retiring status/since/collateral not established")
            back=same([p.call("getPalwAcceptanceReads",dict(reserveBlocks=[],outpoints=[submission["bond"]])) for p in peers],
                      "four retained old collateral reads differ")
            need(back["available"] and back["sink"]==h["block"] and back["outpoints"]==[prior["backing"]],
                 "old collateral UTXO was spent or changed")
            preserved=[]
            for n,p in enumerate(peers,1):
                pages,rows,route=current_rows(p)
                actual=preserved_responsibility_rows(rows,prior["identity"]["bond"])
                actual_map={r["keyHex"]:r for r in actual}
                need(all(actual_map.get(r["keyHex"])==r for r in prior["preservedResponsibilityRows"]),
                     "retirement altered a prior BMR1 or common-service responsibility row")
                preserved.append(dict(node=n,route=route,priorRowsPreserved=len(prior["preservedResponsibilityRows"]),
                    postRows=actual,pages=ref(put(path/f"node-{n}-postretire-route-pages.json",pages))))
            same([x["postRows"] for x in preserved],"four postretirement responsibility views differ")
            lifecycle=dict(kind="retirement",bond=submission["bond"],native=detail,committedBond=now,
                oldCollateral=back["outpoints"][0],priorResponsibilities=prior["preservedResponsibilityRows"],
                preservation=preserved,noWithdrawals=True,retiringSinceDaa=detail["retiringSinceDaa"])
        elif submission["schema"]=="same-claim-replacement-registration-submitted-v1":
            plan=plan_file(EV/"normal-owner-replacement-plan-420p.proposed.json")
            owner=load_keys(check_ref(submission["keys"]),plan)["owners"][submission["owner"]]
            registry=same([read_bonds(p,h) for p in peers],"four registration owner proofs differ")
            b=registry[submission["bond"]]
            need(b["status"]=="active" and b["operatorId"]==owner["operatorId"]
                 and b["ownerPublicKeyHex"]==owner["publicKeyHex"] and b["collateralSompi"]==owner["collateralSompi"]
                 and b["slashedSompi"]==0,"new Bond ownership/operator/collateral differs from native registration")
            details=same([p.call("getPalwBondDetail",dict(bond=submission["bond"])) for p in peers],"four new Bond details differ")
            need(details["available"] and details["found"],"new Bond native detail missing")
            detail=json.loads(details["viewJson"])
            need(detail["status"]=="active" and detail["registeredDaa"]>0
                 and detail["operatorId"]==owner["operatorId"] and detail["collateralSompi"]==owner["collateralSompi"],
                 "actual native registration lifecycle not established")
            response=ctx.view(peers,"tb1-common-candidates",h["block"]+"/100000000/8")["value"]
            need(response["point"]==h["block"] and response["maxCandidates"]==8 and response["exposureSompi"]==100000000
                 and len(response["seats"])<=8,"actual inherited ROLE candidate ceiling is not satisfied")
            lifecycle=dict(kind="registration",bond=submission["bond"],owner=submission["owner"],native=detail,
                committedBond=b,actualNativeCandidateInventory=response,originalSignedMaxCandidates=8)
        elif submission["schema"]=="same-claim-replacement-capability-submitted-v1":
            plan=plan_file(EV/"normal-owner-replacement-plan-420p.proposed.json")
            owner=load_keys(check_ref(submission["keys"]),plan)["owners"][submission["owner"]]
            registry=same([read_bonds(p,h) for p in peers],"four capability Bond proofs differ")
            now=registry[submission["bond"]]
            need(now["status"]=="active" and now["ownerPublicKeyHex"]==owner["publicKeyHex"]
                 and now["collateralSompi"]==owner["collateralSompi"],"class declaration altered Bond ownership/collateral")
            detail=same([p.call("getPalwBondDetail",dict(bond=submission["bond"])) for p in peers],"four native class declarations differ")
            need(detail["available"] and detail["found"],"declared Bond detail absent")
            v=json.loads(detail["viewJson"])
            need(v["status"]=="active" and v["capableClasses"]==[MODEL],"native exact Panel model capability not established")
            lifecycle=dict(kind="capability",bond=submission["bond"],owner=submission["owner"],native=v,committedBond=now)
        need(all(p.call("getBlockDagInfo")["sink"]==h["block"] for p in peers),"acceptance source moved")
    return put(path/"accepted.json",dict(schema="same-claim-replacement-ordinary-acceptance-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),source=h,submitted=submission,transactionId=txid,observations=observed,
        lifecycle=lifecycle,selectedAcceptanceVerified=True))

def quote_register(ctx,plan,args):
    out=output_dir(args.out);keysdoc=load_keys(args.keys,plan);owner=keysdoc["owners"][args.owner]
    accepted=read(args.funding_acceptance)
    source_config = reopened_funding_context(ctx, args.funding_acceptance) if args.owner == 0 else ref(ctx.path)
    need(accepted["schema"]=="same-claim-replacement-ordinary-acceptance-v1" and accepted["selectedAcceptanceVerified"]
         and accepted["context"]==source_config,"actual ordinary owner funding acceptance required")
    transfer=accepted["submitted"];review=read(check_ref(transfer["review"]))
    need(review["purpose"]["kind"]=="replacement-collateral-and-registration-fee"
         and review["purpose"]["owner"]==args.owner and review["purpose"]["keys"]==ref(args.keys),"funding belongs to another replacement")
    repair_value=None;repair_graph=None
    if args.owner==0:
        need(args.funding_repair is not None,"owner0 needs the explicit new typed funding repair")
        repair_value,repair_graph=load_funding_repair(ctx,plan,args.keys,args.funding_acceptance,args.funding_repair)
        coin=repair_value['repairedFunding']
    else:
        need(args.funding_repair is None,"only owner0 may consume this one original funding repair")
        coin=accepted['observations'][0]['outputs'][0]
        need(coin['utxoEntry']['amount']==owner['collateralSompi']+REGISTRATION_FLOAT
             and review['purpose']['returnableRegistrationFloatSompi']==REGISTRATION_FLOAT
             and review['purpose']['maximumFeeSompi']==FEE_MAX,"new owner funding float is separate from unchanged fee ceiling")
    point=token(coin['outpoint'])
    with ctx.peers() as peers:
        h,bonds=current(ctx,peers,plan);retired=all_retired(ctx,peers,plan,bonds)
        if repair_value is not None:
            extra=check_ref(repair_value['extraProtected']) if repair_value['extraProtected'] else None
            actual,_,_=repair_source(ctx,peers,plan,owner,repair_graph['outputs'],10,extra)
            need(actual==h==repair_value['source'],"owner0 repaired registration source moved; fresh repair observation required")
            repair_history(peers,h,[repair_graph[k] for k in ('original','topup','consolidated')])
            for p in peers:
                repair_spent(p.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=repair_value['consumedOriginalInputs'])),h,repair_value['consumedOriginalInputs'])
        need(owner["publicKeySha256"] not in {x["ownerPublicKeySha256"] for x in bonds.values()}
             and owner["operatorId"] not in {x["operatorId"] for x in bonds.values()},"permanently registered owner/operator already exists")
        need(len([b for b in bonds.values() if b["status"]=="active"])<8,"original max8 candidate bound reached")
        for p in peers:need(coin in p.call("getUtxosByAddresses",dict(addresses=[owner["address"]]))["entries"],"owner funding no longer present")
        bundle_path=out/"unsigned-bundle.json"
        summary=ctx.query(1,"bond","register-export","--owner-pubkey",owner["publicKeyHex"],
            "--collateral",owner["collateralSompi"],"--payout-address",owner["address"],
            "--payer-address",owner["address"],"--quote-rpc",",".join(RPCS[1:]),"--out",bundle_path)
        b=read(bundle_path);u=coin["utxoEntry"]
        need(b["schema"]=="misaka.palw.bond-bundle.v1" and b["stage"]=="unsigned" and b["signature"]==""
             and b["pubkey"]==owner["publicKeyHex"] and b["collateral"]==owner["collateralSompi"]
             and b["payout_payload"]==owner["addressPayload"] and b["capable_classes"]==[]
             and b["operator_possession"] is True and b["network"]=="devnet-1"
             and b["ruleset_id"]==h["params"] and b["payer_address"]==owner["address"]
             and b["payer_spk"]==u["scriptPublicKey"],"native unsigned registration identity differs")
        need(b["funding"]==dict(txid=coin["outpoint"]["transactionId"],index=coin["outpoint"]["index"],
                 amount=u["amount"],block_daa_score=u["blockDaaScore"],is_coinbase=False)
             and 0<b["fee_sompi"]<=FEE_MAX and b["fee_sompi"]<u["amount"]-b["collateral"],
             "native registration selected another source or exceeded fee budget")
        need(summary["funding"]==point and summary["fee_sompi"]==b["fee_sompi"] and summary["collateral_sompi"]==b["collateral"]
             and summary["nodes"]==b["sources"]==RPCS and summary["floor_sompi"]<=b["collateral"],"native four-node registration summary differs")
        exact_parent(ctx,peers,h,plan)
    return ref(put(out/"registration-review.json",dict(schema="same-claim-replacement-registration-review-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),source=h,keys=ref(args.keys),owner=args.owner,bundle=ref(bundle_path),
        fundingAcceptance=ref(args.funding_acceptance),fundingRepair=ref(args.funding_repair) if args.funding_repair else None,
        actualRegistrationFunding=coin,receiptProducer=ref(Path(__file__).resolve()),
        returnableRegistrationFloatSompi=REPAIR_REGISTRATION_FLOAT if args.owner==0 else REGISTRATION_FLOAT,
        maximumFeeSompi=FEE_MAX,summary=summary,retired=retired,
        changeSompi=u["amount"]-b["collateral"]-b["fee_sompi"],privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))

def run_register(ctx,plan,args):
    _,review=quote_doc(ctx,args.review,"same-claim-replacement-registration-review-v1")
    owner=load_keys(check_ref(review["keys"]),plan)["owners"][review["owner"]]
    bundle_path=check_ref(review["bundle"]);b=read(bundle_path);out=output_dir(args.out);signed=out/"signed-bundle.json"
    sign=ctx.argv(owner["node"],"bond","register-sign",bundle_path,"--key-stdin","--expect-collateral",b["collateral"],
        "--expect-payout",owner["address"],"--max-fee-sompi",b["fee_sompi"],
        "--accept-unverified-state","UNVERIFIED_REMOTE","--out",signed)
    with ctx.peers() as peers:exact_parent(ctx,peers,review["source"],plan)
    put(out/"review.json",dict(sourceReview=ref(args.review),argv=sign,executeFlag=args.execute))
    if not args.execute:return dict(state="prepared-only",review=ref(out/"review.json"))
    sign_dir=out/"sign";sign_dir.mkdir(mode=0o700);run_native(ctx,sign,sign_dir,owner["seedPath"])
    s=read(signed)
    need(s["schema"]=="misaka.palw.bond-signed.v1" and s["network"]=="devnet-1","native signed bundle shape differs")
    for k in ("network_domain","pubkey","collateral","payout_payload","payer_spk","funding","fee_sompi","ruleset_id","expiry_daa"):
        need(s[k]==b[k],"signed native registration changed "+k)
    need(s["bond"]==s["tx_id"]+":0","native new Bond index differs")
    relay=ctx.argv(owner["node"],"bond","register-submit",signed,"--relay",",".join(RPCS),"--relay-min",4,
                   "--max-fee-sompi",b["fee_sompi"],"--no-wait")
    relay_dir=out/"relay";relay_dir.mkdir(mode=0o700);run_native(ctx,relay,relay_dir)
    spk=b["payer_spk"];expected=[(b["collateral"],"000076c440"+b["payout_payload"]+"88a6"),(review["changeSompi"],spk)]
    point=b["funding"]["txid"]+":"+str(b["funding"]["index"])
    with ctx.peers() as peers:rows=pending(ctx,peers,review["source"],[point],expected,s["tx_id"])
    put(out/"pending-four-nodes.json",rows)
    return ref(put(out/"submitted.json",dict(schema="same-claim-replacement-registration-submitted-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),review=ref(args.review),source=review["source"],transactionId=s["tx_id"],
        bond=s["bond"],owner=review["owner"],signed=ref(signed),keys=review["keys"],
        expectedOutputs=[dict(address=owner["address"],amount=v,script=k) for v,k in expected],
        pending=ref(out/"pending-four-nodes.json"),selectedAcceptanceVerified=False)))

def run_retire(ctx,plan,args):
    pre=read(args.preflight)
    need(pre["schema"]=="same-claim-retirement-fee-preflight-v1" and pre["planSha256"]==PLAN_SHA
         and pre["context"]==ref(ctx.path),"fresh exact retirement preflight required")
    inventory=read(check_ref(pre["inventory"]));identity=next(r["identity"] for r in inventory["entries"] if r["identity"]["order"]==pre["order"])
    need(pre["commandSuffix"]==identity["nativeCommandSuffix"] and pre["ownerSeedFile"]==identity["ownerSeedFile"],"retirement owner/command differs")
    out=output_dir(args.out)
    with ctx.peers() as peers:
        h,bonds=exact_parent(ctx,peers,pre["source"],plan)
        need(bonds[pre["bond"]]["status"]=="active","retirement already folded; inspect rather than re-sign")
        wallets=[ctx.query(n,"wallet","utxo","list","--address",pre["ownerAddress"],"--recent",10000) for n in range(1,5)]
        for v in wallets:v["recent"].sort(key=lambda x:x["outpoint"])
        need(wallets==pre["walletViews"],"wallet selectability changed since unsigned fee review")
    argv=ctx.argv(identity["node"],*pre["commandSuffix"])
    put(out/"review.json",dict(preflight=ref(args.preflight),argv=argv,executeFlag=args.execute))
    if not args.execute:return dict(state="prepared-only",review=ref(out/"review.json"))
    # Native Retire has no no-wait flag. After exact four-peer pending proof,
    # stop and reap only this owned CLI waiting for the fold; never cancel or resend.
    put(out/"intent.json",dict(argv=argv,source=h,preflight=ref(args.preflight),
        seedPath=pre["ownerSeedFile"],privateBytesRecorded=False,automaticRetry=False))
    private=secret_input(pre["ownerSeedFile"]);proc=None;failure=None;ready=False;result=None
    wait_stopped=False;forced_wait_stop=False
    try:
        proc=subprocess.Popen(argv,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,
            env={k:v for k,v in os.environ.items() if not k.startswith("MISAKA_")})
        put(out/"owned-native-process.json",dict(pid=proc.pid,argv=argv,privateBytesRecorded=False,automaticRetry=False))
        try:proc.stdin.write(private)
        finally:
            with contextlib.suppress(BrokenPipeError):proc.stdin.close()
            proc.stdin=None
        fee_quote=read(check_ref(pre["nativeQuotes"][0]["quoteFile"]));coin=fee_quote["inputs"][0]
        expected=[(coin["utxoEntry"]["amount"]-pre["feeSompi"],coin["utxoEntry"]["scriptPublicKey"])]
        for _ in range(40):
            with ctx.peers() as peers:
                pools=[p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"] for p in peers]
                if all(len(x)==1 for x in pools):
                    rows=pending(ctx,peers,h,[pre["feeInput"]],expected);ready=True;break
                need(all(len(x)<=1 for x in pools),"unexpected pending transaction while retiring")
                need(all(p.call("getBlockDagInfo")["sink"]==h["block"] for p in peers),"source moved before retirement pending receipt")
            if proc.poll() is not None:break
            time.sleep(0.25)
        if ready:
            put(out/"pending-four-nodes.json",rows);txid=rows[0]["transactionId"]
            put(out/"submitted.json",dict(schema="same-claim-retirement-submitted-v1",planSha256=PLAN_SHA,
                context=ref(ctx.path),source=h,transactionId=txid,bond=pre["bond"],preflight=ref(args.preflight),
                expectedOutputs=[dict(address=pre["ownerAddress"],amount=expected[0][0],script=expected[0][1])],
                pending=ref(out/"pending-four-nodes.json"),selectedAcceptanceVerified=False,noWithdrawals=True))
        need(ready,"native retirement did not produce an exact four-node pending carrier before the bounded review")
    except BaseException as error:
        failure=error
        try:
            with ctx.peers() as peers:
                observed=[dict(node=n,mempool=p.call("getMempoolEntries",
                    dict(includeOrphanPool=True,filterTransactionPool=False))) for n,p in enumerate(peers,1)]
            put(out/"failure-public-mempools.json",observed)
        except BaseException as read_error:
            put(out/"failure-public-read.json",dict(type=type(read_error).__name__,message=str(read_error)))
    finally:
        if proc is not None:
            if ready and failure is None:
                put(out/"stop-owned-wait-intent.json",dict(schema="same-claim-stop-owned-retirement-wait-v1",
                    ownedNativePid=proc.pid,argv=argv,source=h,pending=ref(out/"pending-four-nodes.json"),
                    submitted=ref(out/"submitted.json"),reason="exact four-node pending carrier recorded",
                    stopsOnlyPostSubmissionWait=True,cancelsTransaction=False,automaticResigning=False))
            if proc.poll() is None:
                proc.terminate()
                wait_stopped=ready and failure is None
            try:stdout,stderr=proc.communicate(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill();forced_wait_stop=True
                stdout,stderr=proc.communicate(timeout=10)
            stdout,n=redact(stdout,private);stderr,m=redact(stderr,private)
            put(out/"native-result.json",dict(exit=proc.returncode,stdout=stdout,stderr=stderr,
                privateInputRedactionEnabled=True,redactions=n+m,privateBytesRecorded=False,
                ownedNativePid=proc.pid,ownedNativeReaped=proc.returncode is not None,
                waitStoppedAfterPendingProof=wait_stopped,ownedWaitForceKilled=forced_wait_stop,
                transactionMayHaveBeenSubmitted=True,automaticRetry=False,automaticResigning=False))
            if ready and failure is None:
                # The exact RPC carrier, rather than a killed monitor's missing JSON,
                # is submission evidence. Its native lifecycle is proved after pacing.
                try:result=json_output(stdout) if stdout.strip() else None
                except BaseException:result=None
    if ready and failure is None:
        try:
            with ctx.peers() as peers:
                after=pending(ctx,peers,h,[pre["feeInput"]],expected,txid)
            put(out/"pending-after-owned-wait-stopped.json",after)
        except BaseException as error:failure=error
    if failure is not None:
        text,_=redact(str(failure).encode(),private)
        put(out/"failure.json",dict(type=type(failure).__name__,message=text,ownedNativePid=proc.pid if proc else None,
            pendingReceiptExists=(out/"submitted.json").exists(),privateBytesRecorded=False,
            transactionMayHaveBeenSubmitted=True,automaticRetry=False,automaticResigning=False))
        raise RuntimeError("retirement adapter stopped; inspect retained public pending/native result; never re-sign automatically") from None
    return ref(put(out/"native-retirement-result.json",dict(schema="same-claim-native-retirement-result-v1",
        planSha256=PLAN_SHA,context=ref(ctx.path),source=h,preflight=ref(args.preflight),native=result,
        state="submitted-awaiting-ordinary-acceptance",submitted=ref(out/"submitted.json"),
        pendingAfterOwnedWaitStopped=ref(out/"pending-after-owned-wait-stopped.json"),
        ownedNativePid=proc.pid,ownedNativeReaped=True,waitStoppedAfterPendingProof=wait_stopped,
        automaticRetry=False,automaticResigning=False,selectedAcceptanceVerified=False,noWithdrawals=True)))

def quote_capability(ctx,plan,args):
    out=output_dir(args.out);keysdoc=load_keys(args.keys,plan);owner=keysdoc["owners"][args.owner]
    accepted=read(args.registration_acceptance)
    need(args.owner in (1,2,3) and accepted["lifecycle"]["kind"]=="registration"
         and accepted["submitted"]["keys"]==ref(args.keys) and accepted["submitted"]["owner"]==args.owner,
         "actual matching shared Panel/dealer registration required")
    bond=accepted["lifecycle"]["bond"]
    with ctx.peers() as peers:
        h,bonds=current(ctx,peers,plan)
        need(bonds[bond]["ownerPublicKeyHex"]==owner["publicKeyHex"] and bonds[bond]["status"]=="active",
             "new shared Bond owner differs")
        raw=same([p.call("getPalwBondDetail",dict(bond=bond)) for p in peers],"four native capability views differ")
        need(raw["available"] and raw["found"],"new Bond detail unavailable")
        detail=json.loads(raw["viewJson"]);need(detail["capableClasses"]==[],"capability already declared; inspect before retrying")
        wallets=[ctx.query(n,"wallet","utxo","list","--address",owner["address"],"--recent",10000) for n in range(1,5)]
        for v in wallets:v["recent"].sort(key=lambda x:x["outpoint"])
        wallet=same(wallets,"four capability wallet views differ")
        need(wallet["total"]==len(wallet["recent"]),"capability wallet view truncated")
        available=sorted([r for r in wallet["recent"] if r["mature"] and not r["bonded"] and not r["reserved"]],
                         key=lambda r:(-r["sompi"],r["outpoint"]))
        need(available and (len(available)==1 or available[0]["sompi"]>available[1]["sompi"]),"new owner fee selection absent or tied")
        coin=available[0];protected,protected_refs=protected_points()
        need(not coin["coinbase"] and not coin.get("heldByVesting",False) and coin["outpoint"] not in protected,
             "capability would consume protected funding")
        quotes=[]
        for n in range(1,5):
            file=out/f"node-{n}.quote.json"
            reply=ctx.query(n,"wallet","quote-send","--from",owner["address"],"--to",owner["address"],
                "--amount",decimal(coin["sompi"]//2),"--maximum-fee-sompi",FEE_MAX,"--out",file)
            need(reply["unsigned"] and reply["privateKeysRead"]==reply["signaturesCreated"]==reply["transactionsSubmitted"]==0,
                 "native fee proxy unexpectedly read a key")
            quotes.append(dict(node=n,quote=read(file),quoteFile=ref(file),reply=reply))
        q=same([x["quote"] for x in quotes],"four capability fee proxy quotes differ")
        need(q["checkpoint"]==h["block"] and len(q["inputs"])==1
             and token(q["inputs"][0]["outpoint"])==coin["outpoint"] and 0<q["feeSompi"]<=FEE_MAX
             and q["feeSompi"]<coin["sompi"],"native one-input capability fee exceeds available reviewed float")
        exact_parent(ctx,peers,h,plan)
    return ref(put(out/"capability-review.json",dict(schema="same-claim-replacement-capability-review-v1",
        planSha256=PLAN_SHA,context=ref(ctx.path),source=h,owner=args.owner,keys=ref(args.keys),bond=bond,
        registrationAcceptance=ref(args.registration_acceptance),walletViews=wallets,nativeQuotes=quotes,
        feeInput=coin["outpoint"],feeSompi=q["feeSompi"],maximumFeeSompi=FEE_MAX,declare=[MODEL],
        commandSuffix=["bond","capability","--key-stdin","--bond",bond,"--class-id",MODEL,"--declare",MODEL,"--yes"],
        feeQuoteIsProxyForSharedNativeEstimate=True,proxyMassAdmissionIsNotCapabilityAdmission=True,
        actualNativeCapabilityAdmissionStillRequired=True,protectedSources=protected_refs,
        privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))

def run_capability(ctx,plan,args):
    _,review=quote_doc(ctx,args.review,"same-claim-replacement-capability-review-v1")
    owner=load_keys(check_ref(review["keys"]),plan)["owners"][review["owner"]]
    expected=["bond","capability","--key-stdin","--bond",review["bond"],"--class-id",MODEL,"--declare",MODEL,"--yes"]
    need(review["declare"]==[MODEL] and review["commandSuffix"]==expected,"reviewed Panel class declaration changed")
    with ctx.peers() as peers:
        exact_parent(ctx,peers,review["source"],plan)
        wallets=[ctx.query(n,"wallet","utxo","list","--address",owner["address"],"--recent",10000) for n in range(1,5)]
        for v in wallets:v["recent"].sort(key=lambda x:x["outpoint"])
        need(wallets==review["walletViews"],"new owner fee source changed before capability signature")
    out=output_dir(args.out);argv=ctx.argv(owner["node"],*expected)
    put(out/"review.json",dict(sourceReview=ref(args.review),argv=argv,executeFlag=args.execute))
    if not args.execute:return dict(state="prepared-only",review=ref(out/"review.json"))
    answer=run_native(ctx,argv,out,owner["seedPath"])
    q=read(check_ref(review["nativeQuotes"][0]["quoteFile"]));coin=q["inputs"][0]
    outputs=[(coin["utxoEntry"]["amount"]-review["feeSompi"],coin["utxoEntry"]["scriptPublicKey"])]
    with ctx.peers() as peers:rows=pending(ctx,peers,review["source"],[review["feeInput"]],outputs)
    put(out/"pending-four-nodes.json",rows)
    return ref(put(out/"submitted.json",dict(schema="same-claim-replacement-capability-submitted-v1",planSha256=PLAN_SHA,
        context=ref(ctx.path),source=review["source"],review=ref(args.review),native=answer,keys=review["keys"],
        owner=review["owner"],bond=review["bond"],transactionId=rows[0]["transactionId"],
        expectedOutputs=[dict(address=owner["address"],amount=outputs[0][0],script=outputs[0][1])],
        pending=ref(out/"pending-four-nodes.json"),selectedAcceptanceVerified=False)))

REPAIR_TOPUP=100000000
REGISTRATION_FLOAT=100000000
REPAIR_REGISTRATION_FLOAT=50000000
STANDARD_TX_MASS=480000
REPAIR_SCHEMA='same-claim-owner0-registration-funding-repair-v1'
REPAIR_NATIVE_SOURCES={
 'misaka/apps/cli/src/wallet/send_quote.rs':'5bf32b18b40ebabff1677fbceb8d5f66415a2c559e7451db20a659165a70db86',
 'misaka/apps/cli/src/wallet.rs':'d11416f1b9d5f5c868cf30121ea8b8e832a65f62a5872ec1c1e6bbdaec6fc838',
 'misaka/apps/cli/src/operator/bond_remote.rs':'f718ecb3bf912f616f73a06a0bb5568a169c8a6e69a4811777d18eaabfda077c'}

def repair_reserve(head,remaining):
    need(type(remaining) is int and remaining in (10,11,12),'exact remaining repair/registration operations required')
    need(all(type(head[k]) is int and head[k]>=0 for k in ('blue','daa')),'integral actual repair checkpoint required')
    need(head['blue']+16<5750 and head['blue']+3*(remaining-1)+16<5750 and head['daa']<2957,
         'repair plus remaining registration minimum and final16 reserve does not fit')
    return dict(schema='same-claim-registration-repair-reserve-v1',source=head,remainingOperations=remaining,
        normalMinimumChildren=3,maximumChildrenPerCarrier=16,beforeBlue=5750,beforeDaa=2957,
        projectedLastSourcePlusReserve=head['blue']+3*(remaining-1)+16,completionGuaranteed=False)

def repair_script(owner):return '000076c440'+owner['addressPayload']+'88a6'

# This continuation consumes the already accepted owner0 funding from the
# four-peer checkpoint at blue 5698. Every later transfer remains bound to its
# actual submitting context. Receipt bytes and old runtime bindings are immutable.
ORIGINAL_CONFIG = dict(path=str(EV/"continuation-replacement-config-v6-02.json"),
                       sha256="39dd76f0a73ea8693351068e2e0ffc1e64c64cd5bd4690621392bf2455299aa7")
ORIGINAL_FUNDING = dict(path=str(EV/"continuation-register-v10-01-01-owner-funding-0-accept/accepted.json"),
                        sha256="ccfd872e9208867b2ce8bdc0b942694ff5dbf7f4c14e40b4a0eef4444e9fd439")
REOPEN_VERIFIER = dict(path=str(EV/"restart_same_claim_cohort_locks_v6.py"),
                       sha256="522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86")


RETIRED_VERIFIER = dict(path=str(EV/"retired_producer_runtime_v1.py"),
                       sha256="253b02a5c6365b4ad111c1d2ca4ead9cf0aca0fec11676ced9f708406a032fd8")

def reopened_funding_context(ctx, path):
    need(ref(path) == ORIGINAL_FUNDING, "only the fixed accepted owner0 funding can cross the reopen")
    original = read(check_ref(ORIGINAL_FUNDING))
    old = read(check_ref(ORIGINAL_CONFIG))
    current = ctx.c
    runtime_ref = current["runtimeContext"]
    runtime = read(check_ref(runtime_ref))
    lineage_path = check_ref(dict(path=str(EV/"owner0_reopen_lineage.py"), sha256="463d2a76922c9fd5ab9be65d03d96c4cb7504f87c2db9d17d78a2ac859f05145"))
    spec = importlib.util.spec_from_file_location("owner0_lineage", lineage_path)
    lineage = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(lineage)
    retired = runtime.get("schema") == "same-claim-retired-source-runtime-context-v1"
    lineage.verify_reopened_config(old, current, runtime, original, ORIGINAL_CONFIG, retired=retired)
    verifier_ref = RETIRED_VERIFIER if retired else REOPEN_VERIFIER
    verifier_path = check_ref(verifier_ref)
    spec = importlib.util.spec_from_file_location("owner0_reopen_verifier", verifier_path)
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    verified = verifier.current_context(runtime_ref)
    need(verified["contextRef"] == runtime_ref and verified["contextKind"] == runtime["contextKind"],
         "pinned verifier did not authenticate this runtime")
    operation = read(check_ref(runtime["transition"]))
    before = read(check_ref(operation["before"]))
    after = verified["observed"]
    operation_kind = "retired-source-producer-disabled" if retired else "reopen"
    lineage.verify_checkpoint(operation, before, after, original, verifier_ref, operation_kind=operation_kind)
    verifier.capture(verified, require_synced=True)
    return ORIGINAL_CONFIG


def repair_acceptance(ctx,path,*,receipt_context=None):
    reference=ref(path);value=read(check_ref(reference));sub=value['submitted'];rows=value['observations']
    expected_context = ref(ctx.path) if receipt_context is None else receipt_context
    need(value['schema']=='same-claim-replacement-ordinary-acceptance-v1' and value['planSha256']==PLAN_SHA
         and value['context']==expected_context and value['selectedAcceptanceVerified'] is True
         and sub['planSha256']==PLAN_SHA and sub['context']==expected_context
         and value['transactionId']==sub['transactionId'] and re.fullmatch('[0-9a-f]{128}',sub['transactionId']),
         'repair requires actual unchanged typed ordinary acceptance')
    need(len(rows)==4 and [r['node'] for r in rows]==[1,2,3,4]
         and all(r['outputs']==rows[0]['outputs'] and r['acceptingBlock']==rows[0]['acceptingBlock'] for r in rows),
         'repair acceptance lacks exact four-peer outputs/selected acceptance')
    need(len(rows[0]['outputs'])==len(sub['expectedOutputs'])==2,'repair transfers need exactly two ordinary outputs')
    for index,(coin,expected) in enumerate(zip(rows[0]['outputs'],sub['expectedOutputs'])):
        u=coin['utxoEntry'];need(coin['outpoint']==dict(transactionId=sub['transactionId'],index=index)
          and type(coin['outpoint']['index']) is int
          and coin['address']==expected['address'] and u['amount']==expected['amount']
          and u['scriptPublicKey']==expected['script'] and u['isCoinbase'] is False
          and type(u['amount']) is int and u['amount']>0 and type(u['blockDaaScore']) is int and u['blockDaaScore']>=0,
          'repair accepted ordinary output differs from submitted exact output')
    return reference,value

def repair_original(ctx,plan,keys_path,acceptance_path):
    keysdoc=load_keys(keys_path,plan);owner=keysdoc['owners'][0]
    original_context = reopened_funding_context(ctx, acceptance_path)
    reference,accepted=repair_acceptance(ctx,acceptance_path,receipt_context=original_context);sub=accepted['submitted'];review=read(check_ref(sub['review']))
    need(sub['schema']=='same-claim-replacement-transfer-submitted-v1'
         and review['schema']=='same-claim-replacement-transfer-review-v1' and review['planSha256']==PLAN_SHA
         and review['context']==original_context and review['purpose']==dict(kind='replacement-collateral-and-registration-fee',
             owner=0,keys=ref(keys_path),ownerAddress=owner['address'],amountSompi=owner['collateralSompi']+FEE_MAX,
             collateralSompi=owner['collateralSompi']),
         'owner0 repair must preserve the original collateral+5m funding receipt')
    coin=accepted['observations'][0]['outputs'][0]
    need(coin['address']==owner['address'] and coin['utxoEntry']['scriptPublicKey']==repair_script(owner)
         and coin['utxoEntry']['amount']==owner['collateralSompi']+FEE_MAX,
         'original owner0 collateral/float or ownership differs')
    return owner,reference,accepted,coin

def repair_quote(q,head,payer,recipient,script,amount,expected_inputs=None):
    need(set(q)=={'version','purpose','genesis','consensusParamsId','consensusScheduleId','checkpoint','virtualDaaScore',
         'from','to','amountSompi','maximumFeeSompi','coinbaseOnly','inputs','feeSompi','changeSompi',
         'computeMass','transientMass','storageMass','maxBlockMass'},'native repair quote schema differs')
    need(type(q['version']) is int and q['version']==1 and q['purpose']=='ordinary-wallet-unsigned-send' and q['checkpoint']==head['block']
         and q['genesis']==head['genesis'] and q['consensusParamsId']==head['params'] and q['consensusScheduleId']==head['schedule']
         and q['from']==payer and q['to']==recipient and q['amountSompi']==amount and type(q['amountSompi']) is int
         and q['maximumFeeSompi']==FEE_MAX and type(q['maximumFeeSompi']) is int and q['coinbaseOnly'] is False,
         'native repair quote source/owner/amount/fee policy differs')
    need(type(q['virtualDaaScore']) is int and q['virtualDaaScore']>=head['daa']
         and type(q['feeSompi']) is int and 0<q['feeSompi']<=FEE_MAX
         and type(q['maxBlockMass']) is int and q['maxBlockMass']==500000
         and all(type(q[k]) is int and 0<=q[k]<=min(STANDARD_TX_MASS,q['maxBlockMass'])
             for k in ('computeMass','transientMass','storageMass')),
         'native repair quote exceeds unchanged fee or native standard mass cap')
    inputs=q['inputs'];need(len(inputs) in (1,2),'repair permits one treasury or exactly two owner inputs')
    points=[];total=0
    for coin in inputs:
        point=coin['outpoint'];u=coin['utxoEntry'];identifier=token(point)
        need(set(point)=={'transactionId','index'} and re.fullmatch('[0-9a-f]{128}',point['transactionId'])
             and type(point['index']) is int and 0<=point['index']<(1<<32)
             and type(u['amount']) is int and 0<u['amount']<(1<<64) and u['isCoinbase'] is False
             and type(u['blockDaaScore']) is int and u['blockDaaScore']>=0 and u['scriptPublicKey']==script,
             'native repair funding is not exact ordinary owner money')
        points.append(identifier);total+=u['amount']
    need(len(points)==len(set(points)) and total<(1<<64) and type(q['changeSompi']) is int
         and q['changeSompi']==total-amount-q['feeSompi'] and q['changeSompi']>0,
         'native repair input/change conservation differs')
    if expected_inputs is not None:
        need(inputs==expected_inputs,'native repair quote did not select exactly the reviewed inputs/order')
    return dict(inputs=points,amountSompi=amount,feeSompi=q['feeSompi'],changeSompi=q['changeSompi'],
                standardMassMaximum=STANDARD_TX_MASS,blockMassMaximum=q['maxBlockMass'])

def repair_source(ctx,peers,plan,owner,coins,remaining,extra=None):
    head,bonds=current(ctx,peers,plan);retired=all_retired(ctx,peers,plan,bonds)
    need(len(retired)==8 and len([v for v in bonds.values() if v['status']=='active'])==4
         and owner['publicKeySha256'] not in {v['ownerPublicKeySha256'] for v in bonds.values()}
         and owner['operatorId'] not in {v['operatorId'] for v in bonds.values()},
         'repair requires original8 Retiring and preserved4 Active with owner0 still unregistered')
    reserve=repair_reserve(head,remaining);protected,protection=protected_points(extra)
    expected=sorted(coins,key=lambda c:token(c['outpoint']));inventories=[]
    for p in peers:
        got=p.call('getUtxosByAddresses',dict(addresses=[owner['address']]))['entries'];inventories.append(got)
        need(sorted(got,key=lambda c:token(c['outpoint']))==expected,'repair owner inventory differs from exact retained sources')
        need(all(token(c['outpoint']) not in protected and token(c['outpoint']) not in bonds
             and c['address']==owner['address'] and c['utxoEntry']['scriptPublicKey']==repair_script(owner)
             and c['utxoEntry']['isCoinbase'] is False for c in got),'repair would use a protected or nonordinary owner input')
        need(p.call('getBlockDagInfo')['sink']==head['block'],'repair source moved during inventory')
    return head,bonds,dict(retired=retired,reserve=reserve,protectedSources=protection,
                         nativeInventories=inventories,privateKeyReads=0,signatures=0,submissions=0)

def repair_history(peers,head,acceptances):
    evidence=[]
    for value in acceptances:
        sub=value['submitted'];reports=[]
        for p in peers:
            history=p.call('getVirtualChainFromBlock',dict(startHash=sub['source']['block'],includeAcceptedTransactionIds=True))
            found=[v['acceptingBlockHash'] for v in history['acceptedTransactionIds'] if sub['transactionId'] in v['acceptedTransactionIds']]
            need(not history['removedChainBlockHashes'] and found==[value['observations'][0]['acceptingBlock']],
                 'repair source transfer lacks its original unique selected acceptance')
            need(p.call('getBlockDagInfo')['sink']==head['block'],'repair source moved while authenticating history');reports.append(history)
        evidence.append(dict(transactionId=sub['transactionId'],histories=reports))
    return evidence

def quote_storage_topup(ctx,plan,args):
    out=output_dir(args.out);owner,original_ref,original,coin=repair_original(ctx,plan,args.keys,args.original_funding_acceptance)
    payer,script=treasury(plan);tail=original['observations'][0]['outputs'][1]
    need(tail['address']==payer and tail['utxoEntry']['scriptPublicKey']==script,'original funding treasury change differs')
    inputs=[dict(outpoint=tail['outpoint'],utxoEntry=tail['utxoEntry'])]
    with ctx.peers() as peers:
        head,bonds,source=repair_source(ctx,peers,plan,owner,[coin],12,args.extra_protected)
        history=repair_history(peers,head,[original]);protected,protection=protected_points(args.extra_protected)
        need(token(tail['outpoint']) not in protected and token(tail['outpoint']) not in bonds,'topup treasury tail is protected')
        values=[]
        for n in range(1,5):
            path=out/f'node-{n}.quote.json';reply=ctx.query(n,'wallet','quote-send','--from',payer,'--to',owner['address'],
                '--amount',decimal(REPAIR_TOPUP),'--maximum-fee-sompi',FEE_MAX,'--out',path)
            need(reply['ok'] is True and reply['unsigned'] is True and reply['withinLimits'] is True
                 and reply['privateKeysRead']==reply['signaturesCreated']==reply['transactionsSubmitted']==0,
                 'topup must be a successful unsigned native quote')
            values.append(dict(node=n,quote=read(path),reply=reply,path=ref(path)))
        q=same([v['quote'] for v in values],'four native topup quotes differ')
        checked_quote=repair_quote(q,head,payer,owner['address'],script,REPAIR_TOPUP,inputs)
        exact_parent(ctx,peers,head,plan)
    purpose=dict(kind='registration-storage-float-topup',owner=0,keys=ref(args.keys),ownerAddress=owner['address'],
        amountSompi=REPAIR_TOPUP,collateralSompi=owner['collateralSompi'],originalFundingAcceptance=original_ref,
        returnableFloatSompi=REPAIR_TOPUP,maximumFeeSompi=FEE_MAX)
    return ref(put(out/'transfer-review.json',dict(schema='same-claim-replacement-transfer-review-v1',planSha256=PLAN_SHA,
        context=ref(ctx.path),source=head,purpose=purpose,quote=values[0]['path'],allFourQuotes=values,
        protectedSources=protection,treasuryKeyPath=str(TREASURY),receiptProducer=ref(Path(__file__).resolve()),
        repairSource=source,originalAcceptanceHistory=history,quoteContract=checked_quote,nativeRuleSources=REPAIR_NATIVE_SOURCES,
        extraProtected=ref(args.extra_protected) if args.extra_protected else None,privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))

def repair_topup(ctx,plan,keys_path,original_path,topup_path):
    owner,original_ref,original,coin=repair_original(ctx,plan,keys_path,original_path)
    topup_ref,topup=repair_acceptance(ctx,topup_path);sub=topup['submitted'];review=read(check_ref(sub['review']))
    expected=dict(kind='registration-storage-float-topup',owner=0,keys=ref(keys_path),ownerAddress=owner['address'],
        amountSompi=REPAIR_TOPUP,collateralSompi=owner['collateralSompi'],originalFundingAcceptance=original_ref,
        returnableFloatSompi=REPAIR_TOPUP,maximumFeeSompi=FEE_MAX)
    need(sub['schema']=='same-claim-replacement-transfer-submitted-v1' and review['schema']=='same-claim-replacement-transfer-review-v1'
         and review['context']==ref(ctx.path) and review['planSha256']==PLAN_SHA and review['purpose']==expected
         and review['receiptProducer']==ref(Path(__file__).resolve()) and review['nativeRuleSources']==REPAIR_NATIVE_SOURCES,
         'topup acceptance does not descend from the exact reviewed original owner0 funding')
    need(sub['source']==review['source'],'topup actual source differs from its unsigned review')
    q=repair_review_quotes(review);tail=original['observations'][0]['outputs'][1];payer,script=treasury(plan)
    contract=repair_quote(q,review['source'],payer,owner['address'],script,REPAIR_TOPUP,[dict(outpoint=tail['outpoint'],utxoEntry=tail['utxoEntry'])])
    need(contract==review['quoteContract'],'topup native quote contract changed')
    topcoin=topup['observations'][0]['outputs'][0]
    need(topcoin['utxoEntry']['amount']==REPAIR_TOPUP and topcoin['address']==owner['address']
         and topcoin['utxoEntry']['scriptPublicKey']==repair_script(owner) and topcoin['outpoint']!=coin['outpoint'],
         'topup is not the separate exact100m owner0 ordinary coin')
    return owner,original_ref,original,coin,topup_ref,topup,topcoin

def quote_consolidation(ctx,plan,args):
    out=output_dir(args.out)
    owner,original_ref,original,coin,topup_ref,topup,topcoin=repair_topup(ctx,plan,args.keys,args.original_funding_acceptance,args.topup_acceptance)
    amount=owner['collateralSompi']+REPAIR_REGISTRATION_FLOAT;script=repair_script(owner)
    inputs=[dict(outpoint=v['outpoint'],utxoEntry=v['utxoEntry']) for v in (coin,topcoin)]
    need(coin['utxoEntry']['amount']>topcoin['utxoEntry']['amount'] and amount>coin['utxoEntry']['amount'],
         'consolidation must require both exact largest-first ordinary inputs')
    with ctx.peers() as peers:
        head,bonds,source=repair_source(ctx,peers,plan,owner,[coin,topcoin],11,args.extra_protected)
        history=repair_history(peers,head,[original,topup]);values=[]
        for n in range(1,5):
            path=out/f'node-{n}.quote.json';reply=ctx.query(n,'wallet','quote-send','--from',owner['address'],'--to',owner['address'],
                '--amount',decimal(amount),'--maximum-fee-sompi',FEE_MAX,'--out',path)
            need(reply['ok'] is True and reply['unsigned'] is True and reply['withinLimits'] is True
                 and reply['privateKeysRead']==reply['signaturesCreated']==reply['transactionsSubmitted']==0,
                 'consolidation must be a successful unsigned native quote')
            values.append(dict(node=n,quote=read(path),reply=reply,path=ref(path)))
        q=same([v['quote'] for v in values],'four native consolidation quotes differ')
        checked_quote=repair_quote(q,head,owner['address'],owner['address'],script,amount,inputs)
        need(q['changeSompi']>=REPAIR_REGISTRATION_FLOAT,'consolidation small output leaves insufficient ordinary change')
        exact_parent(ctx,peers,head,plan)
    return ref(put(out/'consolidation-review.json',dict(schema='same-claim-owner0-consolidation-review-v1',planSha256=PLAN_SHA,
        context=ref(ctx.path),source=head,keys=ref(args.keys),owner=0,originalFundingAcceptance=original_ref,topupAcceptance=topup_ref,
        quote=values[0]['path'],allFourQuotes=values,receiptProducer=ref(Path(__file__).resolve()),sourceReview=source,
        originalAcceptanceHistory=history,quoteContract=checked_quote,nativeRuleSources=REPAIR_NATIVE_SOURCES,
        returnableRegistrationFloatSompi=REPAIR_REGISTRATION_FLOAT,maximumFeeSompi=FEE_MAX,
        extraProtected=ref(args.extra_protected) if args.extra_protected else None,
        privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))

def repair_review_quotes(review):
    q=read(check_ref(review['quote']));rows=review['allFourQuotes']
    need(len(rows)==4 and [v['node'] for v in rows]==[1,2,3,4]
         and all(v['quote']==read(check_ref(v['path']))==q and v['reply']['quote']==q
             and v['reply']['ok'] is True and v['reply']['unsigned'] is True and v['reply']['withinLimits'] is True
             and v['reply']['privateKeysRead']==v['reply']['signaturesCreated']==v['reply']['transactionsSubmitted']==0 for v in rows),
         'repair review lost one of its exact four unsigned native quotes')
    need(review['receiptProducer']==ref(Path(__file__).resolve()) and review['nativeRuleSources']==REPAIR_NATIVE_SOURCES,
         'repair review producer/native rule identity differs')
    return q

def validate_topup_before_send(ctx,plan,review):
    purpose=review['purpose'];owner,original_ref,original,coin=repair_original(ctx,plan,check_ref(purpose['keys']),check_ref(purpose['originalFundingAcceptance']))
    need(purpose==dict(kind='registration-storage-float-topup',owner=0,keys=purpose['keys'],ownerAddress=owner['address'],
        amountSompi=REPAIR_TOPUP,collateralSompi=owner['collateralSompi'],originalFundingAcceptance=original_ref,
        returnableFloatSompi=REPAIR_TOPUP,maximumFeeSompi=FEE_MAX),'topup finite purpose changed')
    q=repair_review_quotes(review);tail=original['observations'][0]['outputs'][1];payer,script=treasury(plan)
    result=repair_quote(q,review['source'],payer,owner['address'],script,REPAIR_TOPUP,[dict(outpoint=tail['outpoint'],utxoEntry=tail['utxoEntry'])])
    need(result==review['quoteContract'],'topup native quote contract changed')
    extra=check_ref(review['extraProtected']) if review['extraProtected'] else None
    with ctx.peers() as peers:
        head,bonds,source=repair_source(ctx,peers,plan,owner,[coin],12,extra)
        protected,_=protected_points(extra)
        need(head==review['source'] and token(tail['outpoint']) not in protected and token(tail['outpoint']) not in bonds
             and source['retired']==review['repairSource']['retired'] and source['protectedSources']==review['protectedSources'],
             'topup actual parent/retirement/protected sources changed')
        repair_history(peers,head,[original])
    return result

def consolidation_review(ctx,plan,path):
    _,review=quote_doc(ctx,path,'same-claim-owner0-consolidation-review-v1')
    owner,original_ref,original,coin,topup_ref,topup,topcoin=repair_topup(ctx,plan,check_ref(review['keys']),
        check_ref(review['originalFundingAcceptance']),check_ref(review['topupAcceptance']))
    need(review['owner']==0 and type(review['owner']) is int and review['returnableRegistrationFloatSompi']==REPAIR_REGISTRATION_FLOAT
         and review['maximumFeeSompi']==FEE_MAX,'consolidation fee or returnable float policy changed')
    q=repair_review_quotes(review);amount=owner['collateralSompi']+REPAIR_REGISTRATION_FLOAT
    result=repair_quote(q,review['source'],owner['address'],owner['address'],repair_script(owner),amount,
         [dict(outpoint=v['outpoint'],utxoEntry=v['utxoEntry']) for v in (coin,topcoin)])
    need(q['changeSompi']>=REPAIR_REGISTRATION_FLOAT and result==review['quoteContract'],
         'consolidation change or exact native quote contract differs')
    return review,owner,original,coin,topup,topcoin,q

def ordinary_pending(rows):
    need(len(rows)==4 and [r['node'] for r in rows]==[1,2,3,4],'four exact ordinary pending replies required')
    for row in rows:
        tx=row['transaction']
        need(tx['subnetworkId']=='00'*20 and tx['payload']=='' and type(tx['gas']) is int and tx['gas']==0,
             'repair transaction must remain native ordinary send without lifecycle payload')

def run_consolidation(ctx,plan,args):
    review,owner,original,coin,topup,topcoin,q=consolidation_review(ctx,plan,args.review)
    extra=check_ref(review['extraProtected']) if review['extraProtected'] else None
    with ctx.peers() as peers:
        head,_,source=repair_source(ctx,peers,plan,owner,[coin,topcoin],11,extra)
        need(head==review['source'] and source['retired']==review['sourceReview']['retired']
             and source['protectedSources']==review['sourceReview']['protectedSources'],'consolidation source/retirement/protection changed')
        repair_history(peers,head,[original,topup])
    out=output_dir(args.out);argv=ctx.argv(owner['node'],'wallet','send','--key-stdin','--to',owner['address'],
        '--amount',decimal(q['amountSompi']),'--quote',check_ref(review['quote']),'--yes')
    put(out/'review.json',dict(sourceReview=ref(args.review),argv=argv,executeFlag=args.execute,receiptProducer=ref(Path(__file__).resolve())))
    if not args.execute:return dict(state='prepared-only',review=ref(out/'review.json'))
    answer=run_native(ctx,argv,out,owner['seedPath']);put(out/'native-answer.json',answer)
    need(answer['ok'] is True and answer['dryRun'] is False and answer['from']==answer['to']==owner['address']
         and answer['inputs']==2 and answer['amountSompi']==q['amountSompi'] and answer['feeSompi']==q['feeSompi']
         and answer['changeSompi']==q['changeSompi'],'native consolidation answer differs; retain any actual submission')
    expected=[(q['amountSompi'],repair_script(owner)),(q['changeSompi'],repair_script(owner))]
    with ctx.peers() as peers:rows=pending(ctx,peers,head,[token(v['outpoint']) for v in q['inputs']],expected,answer['txid'])
    ordinary_pending(rows);put(out/'pending-four-nodes.json',rows)
    return ref(put(out/'submitted.json',dict(schema='same-claim-owner0-consolidation-submitted-v1',planSha256=PLAN_SHA,
        context=ref(ctx.path),source=head,review=ref(args.review),transactionId=answer['txid'],owner=0,keys=review['keys'],
        originalFundingAcceptance=review['originalFundingAcceptance'],topupAcceptance=review['topupAcceptance'],
        expectedOutputs=[dict(address=owner['address'],amount=a,script=s) for a,s in expected],
        pending=ref(out/'pending-four-nodes.json'),receiptProducer=ref(Path(__file__).resolve()),selectedAcceptanceVerified=False)))

def repair_pending_proof(sub,q,recipient_script):
    path=EV/'native_worker_wire.py';digest='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
    check_ref(dict(path=str(path),sha256=digest))
    spec=importlib.util.spec_from_file_location('registration_repair_native_wire',path)
    wire=importlib.util.module_from_spec(spec);spec.loader.exec_module(wire)
    rows=read(check_ref(sub['pending']));ordinary_pending(rows)
    payer_script=q['inputs'][0]['utxoEntry']['scriptPublicKey']
    expected=[(q['amountSompi'],recipient_script),(q['changeSompi'],payer_script)];canonical=[]
    for row in rows:
        tx=wire.core(row['transaction']);identifier=wire.transaction_id(tx)
        need(identifier==tx['id']==row['transactionId']==sub['transactionId']
             and [v['previousOutpoint'] for v in tx['inputs']]==[v['outpoint'] for v in q['inputs']]
             and [(v['value'],v['scriptPublicKey']) for v in tx['outputs']]==expected,
             'retained repair pending ID/inputs/outputs differ from exact native quote')
        canonical.append(wire.encode(tx).hex())
    need(all(v==canonical[0] for v in canonical),'four signed ordinary repair bytes differ')
    return dict(pending=sub['pending'],nativeWire=dict(path=str(path),sha256=digest),
                transactionId=sub['transactionId'],inputs=[token(v['outpoint']) for v in q['inputs']])

def repair_consolidated(ctx,plan,keys_path,original_path,topup_path,consolidation_path):
    owner,original_ref,original,coin,topup_ref,topup,topcoin=repair_topup(ctx,plan,keys_path,original_path,topup_path)
    consolidated_ref,consolidated=repair_acceptance(ctx,consolidation_path);sub=consolidated['submitted']
    need(sub['schema']=='same-claim-owner0-consolidation-submitted-v1' and sub['owner']==0 and sub['keys']==ref(keys_path)
         and sub['receiptProducer']==ref(Path(__file__).resolve()) and sub['originalFundingAcceptance']==original_ref
         and sub['topupAcceptance']==topup_ref,'consolidation acceptance changes original/topup source lineage')
    review,_,_,_,_,_,q=consolidation_review(ctx,plan,check_ref(sub['review']))
    need(sub['source']==review['source'],'consolidation actual source differs from native quote')
    proof=repair_pending_proof(sub,q,repair_script(owner))
    topup_review=read(check_ref(topup['submitted']['review']));topup_quote=read(check_ref(topup_review['quote']))
    topup_proof=repair_pending_proof(topup['submitted'],topup_quote,repair_script(owner))
    outputs=consolidated['observations'][0]['outputs'];large,change=outputs
    need(large['utxoEntry']['amount']==owner['collateralSompi']+REPAIR_REGISTRATION_FLOAT
         and change['utxoEntry']['amount']==q['changeSompi']>=REPAIR_REGISTRATION_FLOAT
         and all(v['address']==owner['address'] and v['utxoEntry']['scriptPublicKey']==repair_script(owner) for v in outputs),
         'repaired funding is not the exact new single ordinary source plus retained change')
    return dict(owner=owner,original=original,originalRef=original_ref,originalCoin=coin,topup=topup,topupRef=topup_ref,
                topupCoin=topcoin,consolidated=consolidated,consolidatedRef=consolidated_ref,
                outputs=outputs,quote=q,pendingProofs=[topup_proof,proof])

def finish_funding_repair(ctx,plan,args):
    graph=repair_consolidated(ctx,plan,args.keys,args.original_funding_acceptance,args.topup_acceptance,args.consolidation_acceptance)
    owner=graph['owner'];out=output_dir(args.out)
    with ctx.peers() as peers:
        head,_,source=repair_source(ctx,peers,plan,owner,graph['outputs'],10,args.extra_protected)
        histories=repair_history(peers,head,[graph[k] for k in ('original','topup','consolidated')])
        old=[token(graph[k]['outpoint']) for k in ('originalCoin','topupCoin')];backing=[]
        for p in peers:
            reply=p.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=old))
            repair_spent(reply,head,old)
            backing.append(reply)
        exact_parent(ctx,peers,head,plan)
    value=dict(schema=REPAIR_SCHEMA,status='PASS',receiptProducer=ref(Path(__file__).resolve()),planSha256=PLAN_SHA,
        context=ref(ctx.path),source=head,keys=ref(args.keys),owner=0,originalFundingAcceptance=graph['originalRef'],
        topupAcceptance=graph['topupRef'],consolidationAcceptance=graph['consolidatedRef'],
        originalFunding=graph['originalCoin'],repairedFunding=graph['outputs'][0],ordinaryChange=graph['outputs'][1],
        consumedOriginalInputs=old,actualSpentReads=backing,selectedHistories=histories,pendingProofs=graph['pendingProofs'],
        sourceReview=source,collateralSompi=owner['collateralSompi'],returnableTopupSompi=REPAIR_TOPUP,
        returnableRegistrationFloatSompi=REPAIR_REGISTRATION_FLOAT,maximumFeePerTransactionSompi=FEE_MAX,
        nativeRuleSources=REPAIR_NATIVE_SOURCES,extraProtected=ref(args.extra_protected) if args.extra_protected else None,
        originalReceiptRewritten=False,ordinaryFundingOnly=True,registrationPerformed=False,
        privateKeyReads=0,signaturesCreated=0,transactionsSubmitted=0)
    return ref(put(out/'funding-repair.json',value))

def load_funding_repair(ctx,plan,keys_path,original_path,repair_path):
    value=read(repair_path)
    need(value['schema']==REPAIR_SCHEMA and value['status']=='PASS' and value['receiptProducer']==ref(Path(__file__).resolve())
         and value['planSha256']==PLAN_SHA and value['context']==ref(ctx.path) and value['keys']==ref(keys_path)
         and value['owner']==0 and type(value['owner']) is int and value['originalFundingAcceptance']==ref(original_path)
         and value['nativeRuleSources']==REPAIR_NATIVE_SOURCES and value['originalReceiptRewritten'] is False
         and value['ordinaryFundingOnly'] is True and value['registrationPerformed'] is False
         and value['privateKeyReads']==value['signaturesCreated']==value['transactionsSubmitted']==0,
         'unrecognized owner0 typed funding repair')
    graph=repair_consolidated(ctx,plan,keys_path,original_path,check_ref(value['topupAcceptance']),check_ref(value['consolidationAcceptance']))
    need(value['originalFunding']==graph['originalCoin'] and value['repairedFunding']==graph['outputs'][0]
         and value['ordinaryChange']==graph['outputs'][1] and value['pendingProofs']==graph['pendingProofs']
         and value['consumedOriginalInputs']==[token(graph[k]['outpoint']) for k in ('originalCoin','topupCoin')]
         and value['collateralSompi']==graph['owner']['collateralSompi'] and value['returnableTopupSompi']==REPAIR_TOPUP
         and value['returnableRegistrationFloatSompi']==REPAIR_REGISTRATION_FLOAT and value['maximumFeePerTransactionSompi']==FEE_MAX,
         'typed repair relabels actual funding history, collateral, or float')
    need(len(value['actualSpentReads'])==4,'typed repair lacks four retained spent-input reads')
    for reply in value['actualSpentReads']:repair_spent(reply,value['source'],value['consumedOriginalInputs'])
    source=value['sourceReview'];need(source['reserve']==repair_reserve(value['source'],10)
         and len(source['retired'])==8 and len(source['nativeInventories'])==4
         and all(sorted(v,key=lambda c:token(c['outpoint']))==sorted(graph['outputs'],key=lambda c:token(c['outpoint']))
             for v in source['nativeInventories'])
         and source['privateKeyReads']==source['signatures']==source['submissions']==0,
         'typed repair recorded source/reserve/inventory differs')
    for reference in source['protectedSources']:check_ref(reference)
    need(len(value['selectedHistories'])==3,'typed repair lacks its three retained source histories')
    for evidence,accepted in zip(value['selectedHistories'],[graph[k] for k in ('original','topup','consolidated')]):
        need(evidence['transactionId']==accepted['transactionId'] and len(evidence['histories'])==4,
             'typed repair recorded source history identity differs')
        for history in evidence['histories']:
            found=[v['acceptingBlockHash'] for v in history['acceptedTransactionIds']
                   if accepted['transactionId'] in v['acceptedTransactionIds']]
            need(not history['removedChainBlockHashes'] and found==[accepted['observations'][0]['acceptingBlock']],
                 'typed repair lost original unique selected history')
    return value,graph


def repair_spent(reply,head,points):
    expected={p:dict(outpoint=p,present=False,amount=0,scriptVersion=0,scriptHex='',blockDaaScore=0,isCoinbase=False) for p in points}
    rows=reply['outpoints']
    need(reply['available'] is True and reply['sink']==head['block'] and len(rows)==len(points)
         and len({v['outpoint'] for v in rows})==len(points)
         and {v['outpoint']:v for v in rows}==expected
         and all(v['present'] is False and v['isCoinbase'] is False
             and all(type(v[k]) is int for k in ('amount','scriptVersion','blockDaaScore')) for v in rows),
         'original funding/topup were not both consumed by the recorded consolidation')
    return expected


def main():
    p=argparse.ArgumentParser();p.add_argument('--cohort-config',required=True)
    p.add_argument('--plan',default=str(EV/'normal-owner-replacement-plan-420p.proposed.json'))
    sub=p.add_subparsers(dest='mode',required=True)
    modes=('keys','quote-transfer','run-transfer','accept','quote-register','run-register','run-retire',
           'quote-capability','run-capability','quote-storage-topup','quote-consolidation','run-consolidation','finish-funding-repair')
    for name in modes:
        q=sub.add_parser(name);q.add_argument('--out',required=True)
        if name in ('keys','run-transfer','run-register','run-retire','run-capability','run-consolidation'):q.add_argument('--execute',action='store_true')
        if name in ('run-transfer','run-register','run-capability','run-consolidation'):q.add_argument('--review',required=True)
        if name=='quote-transfer':
            group=q.add_mutually_exclusive_group(required=True);group.add_argument('--retire-order',type=int,choices=range(1,6));group.add_argument('--owner',type=int,choices=range(4))
            q.add_argument('--keys');q.add_argument('--extra-protected')
        if name=='quote-register':
            q.add_argument('--keys',required=True);q.add_argument('--owner',type=int,choices=range(4),required=True)
            q.add_argument('--funding-acceptance',required=True);q.add_argument('--funding-repair')
        if name=='quote-capability':
            q.add_argument('--keys',required=True);q.add_argument('--owner',type=int,choices=(1,2,3),required=True)
            q.add_argument('--registration-acceptance',required=True)
        if name in ('quote-storage-topup','quote-consolidation','finish-funding-repair'):
            q.add_argument('--keys',required=True);q.add_argument('--original-funding-acceptance',required=True);q.add_argument('--extra-protected')
        if name in ('quote-consolidation','finish-funding-repair'):q.add_argument('--topup-acceptance',required=True)
        if name=='finish-funding-repair':q.add_argument('--consolidation-acceptance',required=True)
        if name=='accept':q.add_argument('--submitted',required=True)
        if name=='run-retire':q.add_argument('--preflight',required=True)
    a=p.parse_args();plan=plan_file(a.plan);ctx=CohortContext(a.cohort_config)
    fn={'keys':keys,'quote-transfer':quote_transfer,'run-transfer':run_transfer,'quote-register':quote_register,
        'run-register':run_register,'run-retire':run_retire,'quote-capability':quote_capability,'run-capability':run_capability,
        'quote-storage-topup':quote_storage_topup,'quote-consolidation':quote_consolidation,
        'run-consolidation':run_consolidation,'finish-funding-repair':finish_funding_repair}
    if a.mode=='accept':result=ref(acceptance(ctx,read(a.submitted),a.out))
    else:result=fn[a.mode](ctx,plan,a)
    print(json.dumps(result,sort_keys=True))
if __name__=='__main__':main()
