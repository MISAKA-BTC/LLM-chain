"""Confirm holder intents against native operation reservations during paid preparation."""
from testnet12_tb1_continuous_audit import mandate, authority_ids, reservation, point, digest
from testnet12_tb1_ledger_capture import signed_record
from testnet12_public_fence_preflight import require, unique_object
from testnet12_tb1_trial_progress import read, inputs
import json

def data(p):return read(p,private=True)


class Originals:
    def __init__(self,roots,genesis):
        self.roots=tuple(roots)
        require(len(self.roots)==len(set(self.roots))==8 and all(
            p.resolve(strict=True)==p and p==self.roots[0].parent/f'holder-{i}'
            for i,p in enumerate(self.roots)), 'foreign or missing holders')
        self.expected={}
        self.records={}
        self.files={}
        for i,root in enumerate(self.roots):
            paths=[root/name for name in ('resident-duty-key-policy-v1.json','autonomous-operation-policy-v1.json','tb1-continuation-v1.json')]
            self.files.update({path:data(path) for path in paths})
            duty,parent,cont=[json.loads(self.files[path],object_pairs_hook=unique_object) for path in paths]
            terms,policy,prefix=mandate(dict(continuation=cont,parent=parent),genesis)
            actual=authority_ids(duty['terms'],policy)
            require(terms['duty_policy']==actual['duty-keys'] and terms['operation_policy']==actual['operation-policy'],
                    'wrong holder authorities')
            self.expected[i]=(terms,policy,prefix)
    def confirm(self,tx,item,assignment):
        tid=item['transactionId']
        i=item['bond']
        name=item['action']
        require(type(i) is int and 0<=i<8, 'wrong holder index')
        root=self.roots[i]
        terms,policy,prefix=self.expected[i]
        op=terms['operation_policy']
        action=digest(name.removeprefix('funded-action-'))
        require(name=='funded-action-'+action and tid not in self.records,'noncanonical or duplicate action')
        candidates=[]
        for p in root.glob('autonomous-reservation-'+op+'-*'):
            raw=data(p)
            if raw[:64].hex()==action:candidates.append((p,raw))
        require(len(candidates)==1,'missing or repeated operation reservation')
        path,raw=candidates[0]
        slot=path.name.split('-')[-1]
        require(str(int(slot))==slot and 0<=int(slot)<policy['maximum_actions'],'invalid reservation slot')
        source=root/f'tb1-source-v1-{op}-{slot}'
        child=root/f'tb1-child-{action}'
        intent=root/(name+'.intent')
        signed=root/(name+'.signed')
        observed={p:data(p) for p in (source,child,intent,signed)}
        r=reservation(dict(rawHex=raw.hex(),childHex=observed[child].hex(),assignment=assignment,
                     sourcePinHex=observed[source].hex(),txid=tid),prefix)
        require(r['binding']==observed[intent].hex() and r['epoch']==0 and r['fee']==item['fee']
                and r['fee']<=policy['maximum_fee_per_action_sompi'] and r['source']==point(tx['inputs'][0]['previousOutpoint'])
                and r['action']==action and terms['not_before_daa']<=r['daa']<terms['expires_daa']
                and r['amount']==tx['outputs'][0]['value']+item['fee'] and item['inputs']==inputs(tx)
                and signed_record(tx)==observed[signed] and len(observed[signed])==r['size']+64,
                'wrong original, authorization, input or charge')
        self.files.update(observed)
        self.files[path]=raw
        self.records[tid]=dict(owner=i,action=name,intentHex=r['binding'],signedHex=observed[signed].hex())

    def check(self):
        require(all(data(p)==raw for p,raw in self.files.items()),'holder history changed')
        for i,root in enumerate(self.roots):
            terms,policy,prefix=self.expected[i]
            pattern='autonomous-reservation-'+terms['operation_policy']+'-*'
            require({p for p in root.glob(pattern)}=={p for p in self.files if p.parent==root and p.match(pattern)},
                    'outstanding holder reservation')
        return dict(self.records)
