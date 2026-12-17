#!/opt/homebrew/bin/python3
"""Prepare exact ordinary pacing, or a reviewed3..16-child native-worker proof tail.
No signatures, submission, clock advance or runtime changes.
"""
from __future__ import annotations
import argparse, importlib.util, json, os
from pathlib import Path
from normal_owner_replacement import (EV, PLAN_SHA, plan_file, current, pending)
from same_claim_cohorts import CohortContext
from same_claim_orchestrator import need, read, put, ref, check_ref, token
REPAIR_HELPER=EV/"normal_owner_replacement_v3.py"
REPAIR_HELPER_SHA="17e00d54426554ce07990215cb08208b6559cf7ac16e7b4e0e975bcdd86b613a"

def consolidation_authority(ctx,plan,sub):
    helper_ref=dict(path=str(REPAIR_HELPER),sha256=REPAIR_HELPER_SHA)
    helper_path=check_ref(helper_ref)
    spec=importlib.util.spec_from_file_location("replacement_consolidation_authority",helper_path)
    repair=importlib.util.module_from_spec(spec);spec.loader.exec_module(repair)
    review,owner,original,coin,topup,topcoin,quote=repair.consolidation_review(ctx,plan,check_ref(sub["review"]))
    need(sub["receiptProducer"]==helper_ref and sub["owner"]==0 and type(sub["owner"]) is int
         and sub["keys"]==review["keys"] and sub["source"]==review["source"]
         and sub["originalFundingAcceptance"]==review["originalFundingAcceptance"]
         and sub["topupAcceptance"]==review["topupAcceptance"],"exact consolidation producer/source/owner lineage required")
    pending_proof=repair.repair_pending_proof(sub,quote,repair.repair_script(owner))
    expected=[dict(address=owner["address"],amount=amount,script=repair.repair_script(owner))
              for amount in (quote["amountSompi"],quote["changeSompi"])]
    need(sub["expectedOutputs"]==expected,"consolidation submitted output contract differs")
    return dict(repair=repair,helper=helper_ref,owner=owner,original=original,topup=topup,
                quote=quote,review=review,pendingProof=pending_proof)

def prepare(config,submitted,out,worker_scope=None):
    ctx=CohortContext(config);plan=plan_file(EV/"normal-owner-replacement-plan-420p.proposed.json")
    sub=read(submitted)
    need(sub["planSha256"]==PLAN_SHA and sub["context"]==ref(ctx.path)
         and sub["selectedAcceptanceVerified"] is False,"exact unaccepted submitted receipt required")
    runtime=ctx.c.get("runtimeContext");check_ref(runtime)
    consolidation=None
    kind=sub["schema"];refs=[ref(submitted),sub["pending"]];public=read(check_ref(sub["pending"]))
    need(len(public)==4 and all(r["transactionId"]==sub["transactionId"] for r in public),"four native pending receipts required")
    tx=public[0]["transaction"];inputs=[token(r["previousOutpoint"]) for r in tx["inputs"]]
    outputs=[(r["amount"],r["script"]) for r in sub["expectedOutputs"]]
    addresses={r["address"] for r in sub["expectedOutputs"]}
    if kind=="same-claim-retirement-submitted-v1":
        review=read(check_ref(sub["preflight"]));fee=review["feeSompi"];refs.append(sub["preflight"]);label="bond-retirement";addresses.add(review["ownerAddress"])
    else:
        review=read(check_ref(sub["review"]));refs.append(sub["review"])
        if kind=="same-claim-replacement-transfer-submitted-v1":
            quote=read(check_ref(review["quote"]));fee=quote["feeSompi"];refs.append(review["quote"]);label="replacement-funding";addresses.add(quote["from"])
        elif kind=="same-claim-owner0-consolidation-submitted-v1":
            consolidation=consolidation_authority(ctx,plan,sub);quote=consolidation["quote"]
            fee=quote["feeSompi"];label="replacement-consolidation";addresses.add(quote["from"])
            refs+=[review["quote"],consolidation["helper"],sub["keys"],
                   sub["originalFundingAcceptance"],sub["topupAcceptance"]]
        elif kind=="same-claim-replacement-registration-submitted-v1":
            quote=read(check_ref(review["bundle"]));fee=quote["fee_sompi"];refs+=[review["bundle"],sub["signed"]];label="replacement-registration";addresses.add(quote["payer_address"])
        else:
            need(kind=="same-claim-replacement-capability-submitted-v1","unknown replacement carrier")
            fee=review["feeSompi"];label="replacement-capability"
    with ctx.peers() as peers:
        head,_=current(ctx,peers,plan,empty=False)
        need(head==sub["source"],"source changed after submission; inspect acceptance instead of reconstructing a plan")
        if consolidation is not None:
            consolidation["selectedHistories"]=consolidation["repair"].repair_history(
                peers,head,[consolidation["original"],consolidation["topup"]])
        if worker_scope:
            check_ref(ref(worker_scope));rows=[]
            wire=lambda t:{k:t[k] for k in ("version","inputs","outputs","lockTime","subnetworkId","gas","payload","mass")}
            for n,p in enumerate(peers,1):
                pool=p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"]
                primary=[v["transaction"] for v in pool if v["transaction"]["verboseData"]["transactionId"]==sub["transactionId"]]
                need(len(primary)==1 and wire(primary[0])==wire(tx),"saved exact ordinary carrier absent or changed")
                need([token(v["previousOutpoint"]) for v in primary[0]["inputs"]]==inputs
                     and [(v["value"],v["scriptPublicKey"]) for v in primary[0]["outputs"]]==outputs,
                     "ordinary funding or output changed")
                rows.append(dict(node=n,transactionId=sub["transactionId"],transaction=primary[0],
                    additionalPendingIds=[v["transaction"]["verboseData"]["transactionId"] for v in pool
                                          if v["transaction"]["verboseData"]["transactionId"]!=sub["transactionId"]],
                    additionalPendingNeedNativeWorkerScopeReview=True))
        else:rows=pending(ctx,peers,head,inputs,outputs,sub["transactionId"])
        snap,_=ctx.snapshot(peers,True);cal=snap["calendar"]
        need(snap["fleet"]["checkpoint"]==head,"native plan source drift")
    path=Path(out)
    need(path.parent.resolve()==EV and not path.exists(),"new direct EV plan directory required")
    path.mkdir(mode=0o700)
    native_value=dict(source=head,calendar=cal,pending=rows,context=ref(ctx.path),submitted=ref(submitted))
    if consolidation is not None:
        native_value["consolidationAuthority"]=dict(helper=consolidation["helper"],
            pendingProof=consolidation["pendingProof"],selectedHistories=consolidation["selectedHistories"])
    native=ref(put(path/"native-source.json",native_value))
    result=dict(schema="same-claim-current-normal-advance-plan-v1",
        purpose="Accept exactly one "+label+" with native lifecycle verification afterward",
        runtimeContext=runtime,parent={k:head[k] for k in ("block","blue","daa")},mode="transactions",
        children=3,beforeBlue=plan["chain"]["retirementDeadlineExclusiveBlue"],
        beforeDaa=cal["rounds"][2]["releaseFromDaa"],stopAtDaa=None,maxWallSeconds=600,
        transactions=[dict(txid=sub["transactionId"],kind=label,feeSompi=fee,publicEvidence=refs)],
        addresses=sorted(addresses),
        boundsEvidence=[ref(EV/"normal-owner-replacement-plan-420p.proposed.json"),native],
        queriesBefore=[],queriesEach=[],queriesAfter=[])
    if worker_scope:
        result.update(schema="same-claim-native-worker-advance-plan-v1",workerScope=ref(worker_scope),
            minimumChildren=3,children=16)
    need(head["blue"]+result["children"]<result["beforeBlue"] and head["daa"]<result["beforeDaa"],
         "bounded ordinary proof interval reaches actual boundary")
    return ref(put(path/"advance-plan.json",result))
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--cohort-config",required=True)
    p.add_argument("--submitted",required=True);p.add_argument("--out",required=True);p.add_argument("--worker-scope")
    a=p.parse_args();os.umask(0o077);print(json.dumps(prepare(a.cohort_config,a.submitted,a.out,a.worker_scope),indent=2))
if __name__=="__main__":main()
