"""Unsigned devnet-1 funding preparation. No RPC, keys, wallet or transmission.
An accepted receipt identifies a historical output, never a current spend permit.
"""
import struct
import testnet12_tb1_edge_float as funding
import testnet12_tb1_isolated_holders as h
from testnet12_tb1_isolated_holders import initial_payments, before_split, split_sources
from testnet12_selected_carrier import transaction_hash
from testnet12_public_fence_preflight import require
from testnet12_lifecycle_preflight import QUOTE_FEES, FOLLOWER_FEES
SPLIT_CAP=500_000
RECOVERY_CAP=554_025
BINDING_CAP=5_000_000
BINDING_FLOAT=2*BINDING_CAP
BOOT={'committeeBondConsent':721562,'committeeEnrollment':489762,'proposalCarrier1':400000,
      'proposalCarrier2':400000,'quorumCarrier':550000,'capitalAssignmentCarrier':287337,
      'providerCloseBlue':5000000,'providerCloseGreen':5000000}
STAGES={**{k:len(v) for k,v in QUOTE_FEES.items()},**{k:3 for k in FOLLOWER_FEES.values()},'supplierResponse':2}

def pos(p):
    t,i=p['transactionId'],p['index']
    require(type(i) is int and 0<=i<2**32 and bytes.fromhex(t).hex()==t and len(t)==128 and int(t,16)>0,'bad outpoint')
    return t,i

def change_root(manifest,plan,original,rc):
    meta=plan['installed']
    require(meta['deferredAwardProfile'] is False and plan['successors']==6,'wrong duty profile')
    seats=plan['proposal']['seats']
    require(sorted(s['index'] for s in seats)==list(range(4)), 'wrong first seat set')
    original={r['outpoint']['index']:r for r in original} if len(original)==17 else {}
    pay=initial_payments(manifest,meta,list(original.values()),seats,[original[i]['outpoint'] for i in range(41,45)],
                         recovery_cap=RECOVERY_CAP,binding_cap=652062)
    require(len(plan['candidates'])==8,'candidate count')
    tb=h.tb
    origin=manifest[h.PLAN_START:h.PLAN_START+h.PLAN_LEN]
    base=tb.body_for(plan['proposal'],struct.unpack_from('<Q',origin,64+4*h.KEY_WIDTH+48)[0],
                     genesis=meta['genesis'],predecessor=meta['predecessorPlan'])
    assignment=tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT,base).hex()
    bindings=tb.paid_devnet_successor_key_bindings(seats,[plan['candidates'][s['index']]['material'] for s in seats],meta['genesis'])
    envelope=base+b''.join(bytes.fromhex(b['keyCommitment']) for b in bindings)
    seen={meta['premineTxid']}
    protected=set()
    for action,source in pay.items():
        entry=rc[action]; receipt=entry['receipt'];tx=receipt['transaction']
        a=entry['accepted']; child=entry['child']; obs=a['receipt']
        tid=transaction_hash(tx,identifier=True)
        require(tid not in seen and tid==receipt['transactionId']==a['transactionId']==obs['transactionId']
                and transaction_hash(tx)==a['signedHash']==obs['signedHash']
                and a['matchingSyncedPeers']==4 and a['state']=='Accepted' and a['privateClock'] is True
                and a['publicMeasurement'] is False and a['resendAuthorized'] is False,'unmatched isolated payment')
        seen.add(tid)
        require(obs['parent']==receipt['inclusionBlock']==child['verboseData']['selectedParentHash']==a['includedBlock']
                and obs['sources']==[obs['parent']] and obs['acceptingBlock']==child['header']['hash']==a['selected']['sink']
                and child['verboseData']['isChainBlock'] is True and child['header']['acceptedIdMerkleRoot']==obs['acceptedRoot']
                and obs['acceptingDaa']==receipt['acceptingDaa']==child['header']['daaScore']>0,'detached receipt')
        src,=tx['inputs'];coin,=tx['outputs']
        require(tx['subnetworkId']=='4b'+'00'*19 and pos(src['previousOutpoint'])==pos(source['point'])
                and coin['scriptPublicKey']==source['output']['scriptPublicKey']
                and source['output']['value']-coin['value']==source['fee_cap'],'different dedicated fee or destination')
        raw=bytes.fromhex(tx['payload'])
        if action=='recovery':
            require(raw.startswith(b'TB1RCV03'+envelope+origin+b'\x03') and len(raw)==8+len(envelope)+len(origin)+1+3*4628,'unexpected recovery')
            change=dict(outpoint=dict(transactionId=tid,index=0),utxoEntry=dict(amount=coin['value'],
                        scriptPublicKey=coin['scriptPublicKey'],isCoinbase=False,blockDaaScore=receipt['acceptingDaa']))
        else:
            bond=int(action[-1])
            require(raw[:8]==b'TB1KEY02' and raw[72:136].hex()==assignment
                    and raw[200:264].hex()==meta['premineTxid'] and int.from_bytes(raw[264:268],'little')==bond
                    and seats[raw[268]]['index']==bond and raw[136:200].hex()==seats[raw[268]]['operator'],'wrong binding')
    grants = funding.session_inventory({c['bond']:c for c in plan['candidates']},meta,plan['payer'],plan['successors'])
    sponsor = {pos(pt) for grant in grants.values() for pt in grant['authorized_sources']}
    require(len(sponsor)==46,'shared successor float')
    for i,c in enumerate(plan['candidates']):
        source=original[41+i]
        require(c['bond']==i and c['source']==source,'holder origin')
        split=c['split']
        if i==4 and 'sourceOwner' in split:
            require(split['sourceOwner']==funding.producer_key(manifest,meta),'wrong genesis producer')
        if i>=4:
            known=rc['bond-'+str(i-4)]['receipt']
            require(split['bindingChange']['payment']['transactionId']==known['transactionId']
                    and split['bindingChange']['payment']['transactions']==[known['transaction']],'wrong KEY change')
            source=before_split(source,dict(not_before_daa=plan['proposal']['validFromDaa'],initial_assignment=assignment),split,652062)
        tx=split['transaction']
        tid=transaction_hash(tx,identifier=True)
        require(tid not in seen and tx['verboseData']['transactionId']==tid and tx['verboseData']['hash']==transaction_hash(tx),
                'invalid split roots')
        seen.add(tid)
        if i>=4:
            roots,_,_=funding.partition(source,split,meta,funding.CAP,funding.ACTIONS)
        else:
            roots,_=split_sources(source,split,funding.CAP)
        require(len(roots)==16,'different resident split')
        protected.update(map(pos,roots))
    require(len(protected)==128 and protected.isdisjoint(sponsor) and pos(change['outpoint']) not in protected|sponsor,'overlapping payment origin')
    return change,protected|sponsor,original[41]['address']

def worker_amounts(owners):
    require(len(owners)==2 and len(set(owners))==2 and all(type(o) is int and 0<=o<8 for o in owners),'producer identities')
    return {f'owner{o}.{stage}.{j}':(5_000_000_000 if stage=='supplierResponse' else 416_625_000)
            for o in owners for stage,n in STAGES.items() for j in range(n)}

def unsigned_chain(change,protected,owner0,model_rows,worker_rows,owners):
    """Consume fresh purpose rows only. Never inherit addresses or signers from a prior plan."""
    require(len(protected)==174 and pos(change['outpoint']) not in protected and change['outpoint']['index']==0
            and change['utxoEntry']['isCoinbase'] is False,'non-independent treasury source')
    amounts=worker_amounts(owners)
    require(len(worker_rows)==len(amounts)==40 and len(model_rows)==8 and {r['stage'] for r in model_rows}==BOOT.keys(),
            'wrong worker or model counts')
    pending=[dict(label='modelBinding',stage='modelBinding',address=owner0,
                  allocationTargetSompi=BINDING_FLOAT,feeCapSompi=BINDING_CAP)]
    for r in sorted(model_rows,key=lambda x:list(BOOT).index(x['stage'])):
        require(r['feeCapSompi']==BOOT[r['stage']] and r['allocationTargetSompi']==416625000,'bootstrap cost')
        pending.append(r)
    for r in worker_rows:
        label=r['label']
        require(label in amounts and r['allocationTargetSompi']==amounts.pop(label),'unexpected worker allocation')
        who,stage,num=label.split('.')
        cap=(650000,325000)[int(num)] if stage=='supplierResponse' else 5000000
        require(type(r['owner']) is int and f"owner{r['owner']}"==who and r['stage']==stage and r['feeCapSompi']==cap,'worker fee')
        pending.append(r)
    require(not amounts and len({r['label'] for r in pending})==49,'duplicate purpose')
    rows=[]
    for r in pending:
        require(all(type(r[k]) is int for k in ('allocationTargetSompi','feeCapSompi'))
                and all(isinstance(r[k],str) and r[k] for k in ('label','stage','address')), 'invalid payment')
        rows.append({k:r[k] for k in ('label','address','stage','allocationTargetSompi','feeCapSompi')})
    nominal=sum(r['allocationTargetSompi'] for r in rows)
    require(nominal==38_331_500_000+BINDING_FLOAT and change['utxoEntry']['amount']>nominal+len(rows)*SPLIT_CAP,
            'treasury bound')
    return dict(name='recoveryChange',original=change['outpoint'],purposes=[r['label'] for r in rows],
                maximumAllocationSompi=nominal, maximumSplitFeeSompi=len(rows)*SPLIT_CAP,
                requirements=rows,signingEnabled=False,liveFundingConfirmed=False)
