"""Append v5 lifecycle/pacing and v3 batch for owners one through three."""
import argparse
import ast
import json
import os
import tempfile

from install_retired_producer_drills import EV, HERE, digest

LIFE = "normal_owner_replacement_v4.py"
PLAN = "prepare_replacement_pacing_plan_v4.py"
BATCH = "normal_retired_replacement_batch_v2.py"
PINS = {LIFE:"c292b80f5ce12de2b8179038855e87b384e6998afdb1ddc2db3e2605376f171d",
        PLAN:"7f23bb5b7d26cb41fc545c99c138a997ef9fcc5d4255d01a245c2ac4a52c5051",
        BATCH:"6a420f5f6ad9be1913318c4f7754e3b9b55894a33949af9c4a155cc5485200bb"}


def variant(name, changes):
    raw = (EV / name).read_bytes()
    if digest(raw) != PINS[name]:
        raise ValueError("changed predecessor " + name)
    text = raw.decode()
    for old,new in changes.items():
        if old not in text:
            raise ValueError("missing binding " + old)
        text = text.replace(old,new)
    ast.parse(text)
    return text.encode()


def operator_domain_entries(files, life, plan, batch):
    """Keep historical producers available while new reviews use PALW operator IDs."""
    text = files[life].decode()
    identities = (HERE / "replacement_operator_identity.py").read_text()
    def replace_once(old, new):
        nonlocal text
        if text.count(old) != 1:
            raise ValueError("unexpected identity source layout: " + old)
        text = text.replace(old, new)
    replace_once("def keys(ctx,plan,args):", identities + "\n\ndef keys(ctx,plan,args):")
    replace_once('public=bytes.fromhex(pub["public_key"]);keysha=', 'public=bytes.fromhex(pub["public_key"]);ids=replacement_ids(public)\n        need(ids["validatorId"]==pub["validator_id"],"CLI validator ID differs")\n        keysha=')
    replace_once('operatorId=pub["validator_id"]','**ids')
    replace_once('dict(schema="same-claim-four-replacement-keys-v1",planSha256', 'dict(schema="same-claim-four-replacement-keys-v2",planSha256')
    replace_once('v["schema"]=="same-claim-four-replacement-keys-v1"', 'v["schema"] in ("same-claim-four-replacement-keys-v1","same-claim-four-replacement-keys-v2")')
    replace_once('    return v\n\ndef treasury', '    v=dict(v, owners=[replacement_identity(row,v["schema"]) for row in v["owners"]])\n    need(len({r["operatorId"] for r in v["owners"]})==4,"replacement operator identities repeat")\n    return v\n\ndef treasury')
    replace_once('            registry=same([read_bonds(p,h) for p in peers],"four registration owner proofs differ")',
                 '            verify_replacement_wire(submission,owner)\n            registry=same([read_bonds(p,h) for p in peers],"four registration owner proofs differ")')
    replace_once('def acceptance(ctx,submission,out):', """def verify_replacement_wire(submission,owner):
    signed=read(check_ref(submission["signed"]));rows=read(check_ref(submission["pending"]))
    txid=submission["transactionId"]
    need(signed["tx_id"]==txid and signed["bond"]==submission["bond"]==txid+":0" and
         signed["pubkey"]==owner["publicKeyHex"] and [r["node"] for r in rows]==[1,2,3,4],"signed operator source differs")
    for row in rows:
        tx=row["transaction"]
        need(tx["verboseData"]["transactionId"]==row["transactionId"]==txid,"pending transaction differs")
        ids=self_operated_registration(bytes.fromhex(tx["payload"]),bytes.fromhex(signed["pubkey"]))
        need(all(owner[k]==value for k,value in ids.items()),"signed owner/operator identity differs")
    return ids

def acceptance(ctx,submission,out):""")
    ast.parse(text)
    current_life = "normal_owner_replacement_v6.py"
    current_plan = "prepare_replacement_pacing_plan_v6.py"
    plan_text = files[plan].decode().replace("from " + life[:-3] + " import", "from " + current_life[:-3] + " import")
    # REPAIR_HELPER and its digest remain the producer of the original consolidation.
    batch_text = files[batch].decode().replace(life[:-3], current_life[:-3]).replace(plan,current_plan)
    batch_text = batch_text.replace(digest(files[life]), digest(text.encode())).replace(digest(files[plan]),digest(plan_text.encode()))
    return {current_life:text.encode(), current_plan:plan_text.encode(), "normal_retired_replacement_batch_v4.py":batch_text.encode()}


def contents():
    life, plan, batch = "normal_owner_replacement_v5.py", "prepare_replacement_pacing_plan_v5.py", "normal_retired_replacement_batch_v3.py"
    reader = (HERE/"remaining_owner_pending_v1.py").read_text()
    files = {}
    files[life] = variant(LIFE, {
        "def pending(ctx,peers,head,expected_inputs,expected_outputs,txid=None):": reader + "\n\ndef pending(ctx,peers,head,expected_inputs,expected_outputs,txid=None):",
        '''    values=[]
    for n,p in enumerate(peers,1):
        mem=p.call("getMempoolEntries",dict(includeOrphanPool=True,filterTransactionPool=False))["mempoolEntries"]
        need(len(mem)==1,"exactly one reviewed transaction must be pending")
        t=mem[0]["transaction"];identifier=t["verboseData"]["transactionId"]''':
            '''    def verify(n,entry):
        t=entry["transaction"];identifier=t["verboseData"]["transactionId"]''',
        '''        need(p.call("getBlockDagInfo")["sink"]==head["block"],"selected source changed before pending review")
        values.append(dict(node=n,transactionId=identifier,transaction=t))
    same([r["transactionId"] for r in values],"four pending transaction ids differ")
    wire=lambda t:{k:t[k] for k in ("version","inputs","outputs","lockTime","subnetworkId","gas","payload","mass")}
    same([wire(r["transaction"]) for r in values],"four pending transaction bodies differ")
    return values''':
            '''        return dict(node=n,transactionId=identifier,transaction=t)
    return propagated_pending(peers,head["block"],verify)''',
        '[(q["amountSompi"],payee_script),(q["changeSompi"],payer_script)])':
            '[(q["amountSompi"],payee_script),(q["changeSompi"],payer_script)],answer["txid"])',
        '"register-sign",bundle_path,"--key-stdin","--expect-collateral"':
            '"register-sign",bundle_path,"--key-stdin","--payer-key-file",owner["seedPath"],"--expect-collateral"',
        'pending(ctx,peers,review["source"],[review["feeInput"]],outputs)':
            'pending(ctx,peers,review["source"],[review["feeInput"]],outputs,answer["txid"])',
        'a=p.parse_args();plan=plan_file(a.plan);ctx=CohortContext(a.cohort_config)':
            '''a=p.parse_args();plan=plan_file(a.plan);ctx=CohortContext(a.cohort_config)
    need(a.mode in ("quote-transfer","quote-register","quote-capability","run-transfer","run-register","run-capability","accept"),"remaining registrations only")
    if a.mode.startswith("quote-"):
        owner=a.owner
    else:
        item=read(a.submitted) if a.mode=="accept" else None
        review=read(check_ref(item["review"])) if item is not None else read(a.review)
        if "purpose" in review:
            need(review["purpose"]["kind"]=="replacement-collateral-and-registration-fee","remaining owner funding only")
            owner=review["purpose"]["owner"]
        else:owner=review["owner"]
        if item is not None:need(item["context"]==ref(ctx.path),"foreign submission")
    need(type(owner) is int and owner in (1,2,3),"only remaining owners one through three are authorized")''',
        "if __name__=='__main__':main()":"if __name__=='__main__':\n    with normal_operation_locks(EV):main()",
    })
    files[plan] = variant(PLAN, {
        'from normal_owner_replacement import (EV, PLAN_SHA, plan_file, current, pending)':
            'from normal_owner_replacement_v5 import (EV, PLAN_SHA, plan_file, current, pending, normal_operation_locks)',
        LIFE:life, PINS[LIFE]:digest(files[life]),
        'if __name__=="__main__":main()':'if __name__=="__main__":\n    with normal_operation_locks(EV):main()',
    })
    # Validate the committed v4 owner0 entry against its original v4 typed funding repair.
    # Every remaining step is bound to this same key set and current cohort.
    check_prefix = '''def retained_prefix(ctx,plan,keys,prefix):
    from normal_owner_replacement_v5 import ORIGINAL_FUNDING
    need(2<=len(prefix)<11 and prefix[0]==ORIGINAL_FUNDING, "original owner0 funding required")
    for r in prefix[1:]:
        value=read(check_ref(r))
        need(value["context"]==ref(ctx.path) and value["submitted"]["context"]==ref(ctx.path),"foreign accepted prefix")
    owner0=read(check_ref(prefix[1]));sub=owner0["submitted"];review=read(check_ref(sub["review"]))
    old=check_ref(dict(path=str(EV/"normal_owner_replacement_v4.py"),sha256="LIFE_DIGEST"))
    need(receipt_identity(owner0)==dict(kind="registration",index=0) and review["owner"]==0
         and sub["keys"]==review["keys"]==keys and review["fundingAcceptance"]==ORIGINAL_FUNDING
         and review["receiptProducer"]==ref(old),"original v4 owner0 registration required")
    import normal_owner_replacement_v4 as native
    repair,_=native.load_funding_repair(ctx,plan,check_ref(keys),check_ref(ORIGINAL_FUNDING),check_ref(review["fundingRepair"]))
    need(review["actualRegistrationFunding"]==repair["repairedFunding"],"owner0 registration lost original repaired funding")
'''.replace("LIFE_DIGEST",PINS[LIFE])
    files[batch] = variant(BATCH, {
        LIFE[:-3]:life[:-3], PLAN:plan,
        "def prepare(a):":check_prefix+"\ndef prepare(a):",
        'if a.stage=="registrations":\n        from': 'retained_prefix(ctx,plan,ref(a.keys),prior)\n    if a.stage=="registrations":\n        from',
        'sequence=steps(p["stage"]);prefix=p["completedPrefix"]':
            '''need(p["stage"]=="registrations","remaining owners only")
    sequence=steps(p["stage"]);prefix=p["completedPrefix"]
    retained_prefix(ctx,plan,p["keys"],prefix)''',
        'p["steps"] and len(p["steps"])<=13':'p["steps"] and len(p["steps"])<=9 and all(s["index"] in (1,2,3) for s in p["steps"])',
        'for r in deps.values():check_ref(r)\n    if not a.execute:':
            'for r in deps.values():check_ref(r)\n    need(deps[str(LIFECYCLE)]["sha256"]=="'+digest(files[life])+'" and deps[str(PACING_PLAN)]["sha256"]=="'+digest(files[plan])+'","changed v5 lifecycle or plan")\n    if not a.execute:',
    })
    files.update(operator_domain_entries(files, life, plan, batch))
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--install",action="store_true")
    opts = parser.parse_args()
    files = contents()
    for name,raw in files.items():
        path = EV / name
        if path.is_symlink() or (path.exists() and path.read_bytes()!=raw):
            raise ValueError("existing different helper at " + str(path))
    if opts.install:
        for name,raw in files.items():
            path=EV/name
            if not path.exists():
                with tempfile.NamedTemporaryFile(dir=EV) as stage:
                    stage.write(raw);stage.flush();os.fsync(stage.fileno())
                    os.link(stage.name,path)
    print(json.dumps({name:digest(raw) for name,raw in files.items()},indent=2))


if __name__=="__main__":
    main()
