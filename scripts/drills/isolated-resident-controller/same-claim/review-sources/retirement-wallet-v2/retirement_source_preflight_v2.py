#!/usr/bin/env python3
"""Public eight-Bond lifecycle source inventory and unsigned retirement fee preflight.
No key reads, signatures, transaction submission, process changes, or clock changes.
"""
from __future__ import annotations
import argparse, contextlib, hashlib, json, sys
from pathlib import Path
from same_claim_orchestrator import EV, ROOT, FLEET, need, read, put, ref, check_ref, same, token, read_bonds, decode_calendar, WsRpc
from collect_retirement_public_aux_v1 import current_rows, proof_rows, lease_inventory
from same_claim_cohorts import CohortContext

PLAN_SHA="b6d12d89ba58c867ad829ba86618b2db5c08152440629940a74bccad4fc54ac0"
MODEL="f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370"
BASE=ROOT/"t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209"
ORD=BASE/"default-schedule-execution/ordinary-bonds"
FIXTURE=BASE/"plan6-native-validation/postfinal-preflight-build-20261209/owner-rejection-regression-prep-20261210/fixture-held5565/node-1.json"

def decimal(n):
    return str(n//100000000)+"."+str(n%100000000).zfill(8)

def plan_file(path):
    path=Path(path).resolve()
    need(hashlib.sha256(path.read_bytes()).hexdigest()==PLAN_SHA,"unreviewed normal replacement plan")
    plan=read(path)
    need(plan["schema"]=="same-claim-normal-owner-replacement-plan-v1" and len(plan["retirements"])==8
         and plan["collateralBudget"]["totalP"]==420,"replacement plan shape differs")
    check_ref(plan["supersedesRejectedProposal"])
    return plan

def identities(plan):
    # Historical file supplies only public identity evidence, never its rejected funding authority.
    historical=read(EV/"panel_and_series_funding_plan.json")
    retained={x["existingGenesisOwner"]:x for x in historical["panelOwners"]+historical["proposedDealerOwners"]}
    result=[]
    for r in plan["retirements"]:
        if r["kind"]=="unused-ordinary-dealer":
            path=ORD/("owner-"+str(r["node"])+"-public.json");pub=read(path)
            address,public=pub["address"],pub["public_key"]
        else:
            path=EV/"panel_and_series_funding_plan.json";pub=retained[r["existingOwnerNumber"]]
            address,public=pub["ownerAddress"],pub["ownerPublicKeyHex"]
        need(len(bytes.fromhex(public))==2592,"retained ML-DSA-87 public key size differs")
        result.append(dict(**r,ownerAddress=address,ownerPublicKeyHex=public,
                    ownerPublicKeySha256=hashlib.sha256(bytes.fromhex(public)).hexdigest(),
                    publicIdentityEvidence=ref(path)))
    return result

def protected_points(extra=None):
    points=set();sources=[]
    for n in range(1,5):
        for name in ("common-fees.json","common-fees-next.json"):
            p=FLEET/f"node-{n}/journal"/name
            v=read(p);sources.append(ref(p))
            for row in v["entries"]:
                value=row["outpoint"]
                if isinstance(value,str) and ":" in value:
                    tx,ix=value.rsplit(":",1)
                    if len(tx)==128 and ix.isdigit():points.add(value)
    fixture=read(FIXTURE);sources.append(ref(FIXTURE))
    need(len(fixture["transactions"])==3,"owner-rejection fixture changed")
    for row in fixture["transactions"]:
        transaction=row["transaction"]
        for i in transaction["inputs"]:points.add(token(i["previousOutpoint"]))
        for i,_ in enumerate(transaction["outputs"]):points.add(row["txid"]+":"+str(i))
    if extra:
        path=Path(extra);v=read(path);sources.append(ref(path))
        need(v["schema"]=="same-claim-additional-protected-inputs-v1","unknown extra protection manifest")
        for point in v["outpoints"]:
            tx,ix=point.rsplit(":",1);need(len(tx)==128 and ix.isdigit(),"bad protected outpoint")
            points.add(point)
    return points,sources

def preserved_responsibility_rows(rows,bond):
    raw=bytes.fromhex(bond["transactionId"]);index=int(bond["index"])
    keypart=raw+index.to_bytes(4,"big");nativepart=raw+index.to_bytes(4,"little")
    result=[]
    for key,value in sorted(rows.items()):
        relevant=(key==b"F"+keypart or (len(key)==77 and key[:1] in (b"L",b"c") and key[1:69]==keypart)
            or (len(key)==134 and key[:1]==b"K" and key[66:]==keypart)
            or (len(key)==133 and key[:1]==b"f" and key[1:69]==keypart)
            or (len(key)==141 and key[:1]==b"H" and key[1:69]==keypart)
            or key.startswith(b"TB1/common-service"))
        if not relevant:continue
        if key[:1]==b"F":
            need(len(value)==148 and value[:68]==nativepart,"BMR1 Source key/value layout differs")
        if key[:1]==b"L":
            need(len(value) in (223,231) and value[:68]==nativepart
                 and int.from_bytes(value[132:140],"little")==int.from_bytes(key[69:77],"big")
                 and value[204] in range(6) and value[213] in (0,1)
                 and len(value)==223+8*value[213],"BMR1 Lot key/value layout differs")
        if key[:1]==b"K":
            need(key[1] in range(1,13) and len(value)==76 and value[:68]==nativepart,"BMR1 duty pointer layout differs")
        result.append(dict(table=212,keyHex=key.hex(),valueHex=value.hex(),
            valueSha256=hashlib.sha256(value).hexdigest()))
    return result

def public_inventory(plan,path,extra=None):
    need(not Path(path).exists(),"inventory output directory must be new")
    targets=identities(plan);points={token(r["bond"]) for r in targets}
    protected,sources=protected_points(extra)
    with contextlib.ExitStack() as stack:
        peers=[stack.enter_context(contextlib.closing(WsRpc(port=p,timeout=45))) for p in range(38120,38124)]
        before=[p.call("getBlockDagInfo") for p in peers]
        tip=same([r["sink"] for r in before],"four selected sinks differ")
        header=same([p.call("getBlock",dict(hash=tip,includeTransactions=False))["block"]["header"] for p in peers],"four headers differ")
        head=dict(block=tip,blue=int(header["blueScore"]),daa=int(header["daaScore"]),
                  parentStateRoot=header["palwStateRoot"],genesis=plan["chain"]["genesis"])
        need(head["blue"]<plan["chain"]["retirementDeadlineExclusiveBlue"],"retirement deadline reached")
        bonds=same([read_bonds(p,head) for p in peers],"four committed Bond collections differ")
        nodes=[];calendars=[]
        for n,p in enumerate(peers,1):
            proof=p.call("getPalwStateProof",dict(blockHash=tip,collection="kernel-aux-v32"))
            _,parent_aux=proof_rows(proof,tip)
            pages,rows,route=current_rows(p);cal=decode_calendar(rows);calendars.append(cal)
            role=bytes.fromhex(cal["rounds"][2]["round"])
            lease=lease_inventory(rows,route["tipDaa"],points)
            nodes.append(dict(node=n,currentRoute=route,currentAuxEqualsHeaderParent=route["auxRoot"]==parent_aux,
                currentRoleFreezePresent=(b"TB1CRF01"+role) in rows,
                currentRoleSelectionPresent=(b"TB1CRA01"+role) in rows,leases=lease,
                routePages=ref(put(Path(path)/f"node-{n}-route-pages.json",pages)),
                headerParentAuxProof=ref(put(Path(path)/f"node-{n}-aux-proof.json",proof))))
        cal=same(calendars,"four current common calendars differ")
        same([x["currentRoute"]["auxRoot"] for x in nodes],"four current responsibility aux roots differ")
        need(cal["epoch"]==plan["chain"]["currentGeneration"] and cal["rounds"][2]["blue"][0]==plan["chain"]["retirementDeadlineExclusiveBlue"],
             "actual retained ROLE retirement boundary differs")
        backing=same([p.call("getPalwAcceptanceReads",dict(reserveBlocks=[],outpoints=sorted(points))) for p in peers],"four original Bond backing views differ")
        need(backing["available"] and backing["sink"]==tip and not backing["reserveBalances"],"native Bond backing context differs")
        backing_map={x["outpoint"]:x for x in backing["outpoints"]}
        need(set(backing_map)==points and all(x["present"] for x in backing_map.values()),"original collateral UTXO absent")
        records=[]
        for r in targets:
            point=token(r["bond"]);row=bonds.get(point)
            need(row is not None and row["operatorId"]==r["registeredOperator"]
                 and row["ownerPublicKeyHex"]==r["ownerPublicKeyHex"],"retirement public owner differs from registered Bond")
            native=same([p.call("getPalwBondDetail",dict(bond=point)) for p in peers],"four native Bond detail views differ")
            need(native["available"] and native["found"],"native lifecycle detail unavailable")
            detail=json.loads(native["viewJson"])
            need(detail["bond"]==point and detail["operatorId"]==r["registeredOperator"],"native lifecycle identity changed")
            coins=same([sorted(p.call("getUtxosByAddresses",dict(addresses=[r["ownerAddress"]]))["entries"],key=lambda c:token(c["outpoint"])) for p in peers],"four owner UTXO sets differ")
            coins=sorted(coins,key=lambda c:token(c["outpoint"]))
            ordinary=[c for c in coins if not c["utxoEntry"]["isCoinbase"] and token(c["outpoint"]) not in bonds]
            unprotected=[c for c in ordinary if token(c["outpoint"]) not in protected]
            records.append(dict(identity=r,committedBond=row,nativeDetail=native,currentDetail=detail,backing=backing_map[point],
                preservedResponsibilityRows=preserved_responsibility_rows(rows,r["bond"]),
                publicUtxos=coins,ordinaryNonBondCoins=ordinary,unprotectedOrdinaryCoins=unprotected,
                protectedPresent=sorted(token(c["outpoint"]) for c in coins if token(c["outpoint"]) in protected),
                rawOrdinaryInventoryIsNotWalletMaturityOrReservationAdmission=True))
        after=[p.call("getBlockDagInfo") for p in peers]
        need([(x["sink"],x["virtualDaaScore"]) for x in before]==[(x["sink"],x["virtualDaaScore"]) for x in after],
             "source moved during lifecycle inventory")
    report=dict(schema="same-claim-retirement-source-inventory-v1",planSha256=PLAN_SHA,source=head,
        calendar=cal,nodes=nodes,entries=records,protectedOutpoints=sorted(protected),protectedSources=sources,
        allCurrentAuxAuthenticated=all(x["currentAuxEqualsHeaderParent"] for x in nodes),
        allLegacyLeasesAbsent=all(not x["leases"]["unexpiredMatching"] for x in nodes),
        allPendingRoleFreezeAndSelectionAbsent=all(not x["currentRoleFreezePresent"] and not x["currentRoleSelectionPresent"] for x in nodes),
        allLegacyLifecycleLocksAbsent=all(x["currentDetail"]["reservedExposureSompi"]=="0"
            and x["currentDetail"]["registrationExposureSompi"]=="0" and x["currentDetail"]["locks"]["liveCount"]==0
            and not x["currentDetail"]["locks"]["truncated"] for x in records),
        noPrivateKeyReads=True,noSignatures=True,noTransactions=True,
        existingBmr1CommonDutiesPreserved=True,withdrawalRequested=False)
    return put(Path(path)/"inventory.json",report)

def common_retirement_wallet_selection(views, owner):
    """Preserve native local reservations while proving the same native largest choice.
    wallet.rs Funding::selectable and bond.rs retire are the pinned native authority.
    Raw per-node views remain unchanged and are rechecked by run_retire before signing.
    """
    import re
    need(type(views) is list and len(views)==4,"four complete native wallet views required")
    fields={"ok","address","total","mature","immature","bonded","reserved",
            "settlementAvailable","vesting","recent"}
    coin_fields={"outpoint","blockDaaScore","sompi","coinbase","mature","bonded","reserved","settlement"}
    categories=("bonded","reserved","mature","immature")
    common=[];selected=[];per_node=[];reserved_union=set()
    for number,view in enumerate(views,1):
        need(type(view) is dict and set(view)==fields and view["ok"] is True
             and view["address"]==owner and type(view["settlementAvailable"]) is bool,
             "native wallet envelope differs")
        need(type(view["total"]) is int and 0<=view["total"]<=10000
             and type(view["recent"]) is list and len(view["recent"])==view["total"],
             "native wallet inventory truncated or malformed")
        rows=sorted(view["recent"],key=lambda x:x["outpoint"])
        points=[];chain_rows=[];reserved=[]
        totals={name:dict(count=0,sompi=0) for name in categories}
        for coin in rows:
            need(type(coin) is dict and coin_fields<=set(coin)
                 and set(coin)<=coin_fields|{"heldByVesting"},"native wallet coin fields differ")
            point=coin["outpoint"]
            need(type(point) is str and re.fullmatch(r"[0-9a-f]{128}:(0|[1-9][0-9]*)",point)
                 and int(point.rsplit(":",1)[1])<=0xffffffff,"native wallet outpoint malformed")
            need(all(type(coin[k]) is bool for k in ("coinbase","mature","bonded","reserved"))
                 and ("heldByVesting" not in coin or type(coin["heldByVesting"]) is bool),
                 "native wallet flags must be exact booleans")
            need(all(type(coin[k]) is int and 0<=coin[k]<=0xffffffffffffffff
                     for k in ("blockDaaScore","sompi")),"native wallet amount/DAA malformed")
            points.append(point)
            category=next((name for name in categories[:-1] if coin[name]),"immature")
            totals[category]["count"]+=1;totals[category]["sompi"]+=coin["sompi"]
            if coin["reserved"]:reserved.append(point);reserved_union.add(point)
            chain_rows.append({k:v for k,v in coin.items() if k!="reserved"})
        need(len(set(points))==len(points),"native wallet repeated an outpoint")
        for name in categories:
            actual=view[name]
            need(type(actual) is dict and set(actual)=={"count","sompi"}
                 and all(type(actual[k]) is int and actual[k]>=0 for k in actual)
                 and actual==totals[name],"native wallet totals disagree with complete native rows")
        common.append(dict(envelope={k:v for k,v in view.items() if k not in (*categories,"recent")},
                           rows=chain_rows))
        available=sorted((coin for coin in rows if coin["mature"] and not coin["bonded"]
                          and not coin["reserved"]),key=lambda coin:(-coin["sompi"],coin["outpoint"]))
        need(available and (len(available)==1 or available[0]["sompi"]>available[1]["sompi"]),
             "retirement largest selectable input is absent or tied on a native node")
        selected.append(available[0])
        per_node.append(dict(node=number,selectedOutpoint=available[0]["outpoint"],reservedOutpoints=reserved,
                             nativeTotals=totals))
    same(common,"four native wallet chain rows or nonlocal metadata differ")
    choice=same(selected,"four native wallets select different retirement inputs")
    need(choice["outpoint"] not in reserved_union,"retirement input is locally reserved on a native node")
    return choice,dict(schema="same-claim-native-retirement-common-selection-v1",
        selectedOutpoint=choice["outpoint"],perNode=per_node,reservedOutpointsUnion=sorted(reserved_union),
        allNativeRowsAndTotalsVerified=True,rawPerNodeReservationsPreserved=True,
        selectedCoinUnreservedOnAllFour=True,nativeSelectabilityRule="mature && !bonded && !reserved",
        selectionRule="same unique largest selectable input on every native node",
        nativeSignaturesCreated=0,nativeTransactionsSubmitted=0)

def unsigned_quote(config,inventory,order,out):
    ctx=CohortContext(config);record=read(inventory)
    need(record["schema"]=="same-claim-retirement-source-inventory-v1" and record["planSha256"]==PLAN_SHA,"unknown lifecycle inventory")
    need(record["allCurrentAuxAuthenticated"] and record["allLegacyLeasesAbsent"]
         and record["allPendingRoleFreezeAndSelectionAbsent"] and record["allLegacyLifecycleLocksAbsent"],
         "current native lifecycle/legacy lease/ROLE guards are not proved")
    identity=next(x for x in record["entries"] if x["identity"]["order"]==order)
    need(identity["currentDetail"]["status"]=="active","this Bond is not Active; inspect acceptance before retrying")
    owner=identity["identity"]["ownerAddress"];destination=Path(out)
    need(not destination.exists(),"quote directory must be new");destination.mkdir(parents=True,mode=0o700)
    with ctx.peers() as peers:
        snap=ctx.snapshot(peers);head=snap["fleet"]["checkpoint"]
        need(all(head[k]==record["source"][k] for k in ("block","blue","daa","parentStateRoot")),"lifecycle inventory is stale")
        pools=[p.call("getMempoolEntries",dict(includeOrphanPool=False,filterTransactionPool=False)) for p in peers]
        need(all(not r["mempoolEntries"] for r in pools),"retirement fee selection requires empty four-node mempools")
        views=[ctx.query(n,"wallet","utxo","list","--address",owner,"--recent",10000) for n in range(1,5)]
        for v in views:v["recent"].sort(key=lambda x:x["outpoint"])
        selected,wallet_selection=common_retirement_wallet_selection(views,owner)
        need(selected["outpoint"] not in record["protectedOutpoints"] and not selected.get("heldByVesting",False),
             "native retirement would consume retained duty funding or held vesting")
        need(not selected["coinbase"],"use an accepted ordinary fee output for reviewed retirement")
        amount=selected["sompi"]//2;need(amount>5000000,"fee float must permit a balanced unsigned one-input quote")
        quotes=[]
        for n in range(1,5):
            target=destination/f"node-{n}.quote.json"
            reply=ctx.query(n,"wallet","quote-send","--from",owner,"--to",owner,"--amount",decimal(amount),
                            "--maximum-fee-sompi",5000000,"--out",target)
            q=read(target)
            need(reply["unsigned"] is True and reply["withinLimits"] is True
                 and reply["privateKeysRead"]==reply["signaturesCreated"]==reply["transactionsSubmitted"]==0,
                 "native quote is not unsigned")
            quotes.append(dict(node=n,reply=reply,quote=q,quoteFile=ref(target)))
        q=same([x["quote"] for x in quotes],"four unsigned fee quotes differ")
        need(q["checkpoint"]==head["block"] and q["from"]==q["to"]==owner and q["amountSompi"]==amount
             and len(q["inputs"])==1 and token(q["inputs"][0]["outpoint"])==selected["outpoint"]
             and 0<q["feeSompi"]<=5000000,"native one-input retirement fee formula is not bound to reviewed source")
        after=ctx.snapshot(peers)["fleet"]["checkpoint"]
        need(after==head,"source changed during unsigned retirement fee quote")
    return put(destination/"retirement-fee-preflight.json",dict(schema="same-claim-retirement-fee-preflight-v1",
        context=ref(ctx.path),inventory=ref(inventory),planSha256=PLAN_SHA,source=head,order=order,
        bond=identity["currentDetail"]["bond"],ownerAddress=owner,ownerPublicKeySha256=identity["identity"]["ownerPublicKeySha256"],
        feeInput=selected["outpoint"],feeSompi=q["feeSompi"],maximumFeeSompi=5000000,
        walletViews=views,walletSelection=wallet_selection,walletPreflightProducer=ref(Path(__file__).resolve()),
        nativeQuotes=quotes,commandSuffix=identity["identity"]["nativeCommandSuffix"],
        ownerSeedFile=identity["identity"]["ownerSeedFile"],
        feeFormulaSource="bond::retire estimate_fee(key,params,1,false) delegates to wallet/send_quote::estimate_send_fee(params,payerScript,1)",
        quotePurpose="Unsigned fee and source evidence only; the self-send is never signed or submitted.",
        nativeRetirementAdmissionStillRequired=True,privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0))

def main():
    p=argparse.ArgumentParser();p.add_argument("--plan",default=str(EV/"normal-owner-replacement-plan-420p.proposed.json"))
    sub=p.add_subparsers(dest="mode",required=True)
    x=sub.add_parser("inventory");x.add_argument("--out",required=True);x.add_argument("--extra-protected")
    q=sub.add_parser("quote");q.add_argument("--cohort-config",required=True);q.add_argument("--inventory",required=True)
    q.add_argument("--order",type=int,choices=range(1,9),required=True);q.add_argument("--out",required=True)
    a=p.parse_args();plan=plan_file(a.plan)
    path=public_inventory(plan,a.out,a.extra_protected) if a.mode=="inventory" else unsigned_quote(a.cohort_config,a.inventory,a.order,a.out)
    print(json.dumps(dict(receipt=ref(path),privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)))
if __name__=="__main__":main()
