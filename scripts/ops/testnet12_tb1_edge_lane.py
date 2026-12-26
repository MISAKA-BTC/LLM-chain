"""Single-flight pre-worker carriage. Private edge trial only. No signing or submission."""
from copy import deepcopy
from testnet12_tb1_edge_model_gate import GROUPS, PIN
from testnet12_tb1_trial_fleet import Fleet, carrier, progress, _transaction, require
import testnet12_tb1_edge_paid_inputs as funding

TAGS={'wallet':'WALLET01','model':'MODEL001'}

def key(o):
    return progress.outpoint(o)

def identity(tx,verbose):
    tid=carrier.transaction_hash(tx,identifier=True)
    signed=carrier.transaction_hash(tx)
    if verbose or tx.get('verboseData') is not None:
        require((tx['verboseData']['transactionId'],tx['verboseData']['hash'])==(tid,signed),'detached tx metadata')
    return tid,signed

def room(point,rounds):
    # Use only gaps before the next Ready submissions. Leave two edges for
    # carriage and acceptance and an additional margin *before* VSS cut 3.
    if rounds.generation['generation']!=1 or rounds.predecessor is not None:
        return False
    blue=point['blue']
    require(rounds.point==point and point['virtual']<732,'changed selection or missed first epoch')
    for purpose in ('PANEL','EXEC','ROLE'):
        cuts=rounds.proposal['rounds'][purpose]['vssAndFreezeBlue']
        require(len(cuts)==6 and cuts==sorted(set(cuts)), 'invalid generation clock')
        if blue+2<=cuts[3]-8:
            return True
        if blue<=cuts[4]+4:
            return False
    return False

class Lane:
    def __init__(self, fleet, plan, pin, addresses, owners):
        native=fleet.after
        require(type(fleet) is Fleet and 'transaction' not in vars(fleet) and not hasattr(fleet,'pool_transaction')
                and native['network']=='devnet-1' and native['build']['privateIntegrationConfig'] is True
                and native['build']['privateIntegrationClock'] is True and native['build']['sourceCommit']==PIN
                and plan['identity']['sourceCommit']==PIN and native['genesis']==plan['identity']['genesis']
                and list(fleet.ids)==plan['peers'] and len(set(fleet.ids))==8 and list(fleet.epochs)==[0]*8
                and funding.pin(plan)==pin and len(owners)==128,'wrong private fleet')
        self.labels=list(plan['chain']['purposes'])
        require(len(set(self.labels))==len(self.labels)==49,'wrong purpose count')
        self.steps=[('wallet',label) for label in self.labels]+[('model',stage) for stage in GROUPS]
        self.f=fleet
        self.addresses={funding.script(addr):addr for addr in addresses}
        self.owners=owners
        self.source=key(plan['root']['outpoint'])
        self.payer=funding.script(plan['payer'])
        self.expected={r['label']:r for r in plan['chain']['requirements']}
        self.outputs={}
        self.stages=[]
        self.active=None
        self.sealed=False
        self.spent=set()
        self.originals={}
        self.f.transaction=self.transaction
        self.f.pool_transaction=self.pool

    def transaction(self,tx):
        tid,signed=identity(tx,True)
        if tid in self.originals:
            item=self.originals[tid]
            require(item['signedHash']==signed and item['inputs']==progress.inputs(tx),'changed bootstrap witness')
            return deepcopy(item)
        return _transaction(tx)

    def pool(self,tx):
        row=self.transaction(tx)
        if row['tag'] in TAGS.values():
            require(self.active is not None and self.active['block'] is None
                    and row['transactionId'] in self.active['ids'],'repeated setup packet')
        return row

    def review_ready(self,point):
        """The CLI reviews state committed for the selected parent of the tip."""
        if not self.stages or self.stages[-1]['kind']!='model':
            return True
        cut=self.stages[-1]['accepted']
        previous = self.review_point
        # A Blue jump is still one edge. Follow every observed parent even
        # when another duty occupies the first child after model acceptance.
        if point['sink'] == previous['sink']:
            require(point['blue'] == previous['blue'], 'changed selected score')
        else:
            require(point['blue'] > previous['blue'] and point['parent'] == previous['sink']
                    and point['sink'] != cut['sink'], 'detached model acceptance')
            self.review_point = dict(blue=point['blue'], sink=point['sink'])
        return point['sink'] != cut['sink']

    def arm(self,point,bundle):
        require(not self.sealed and self.active is None and len(self.stages)<len(self.steps),'repeated setup')
        self.sealed=True
        kind,stage=self.steps[len(self.stages)]
        require(set(bundle)=={'kind','stage','packets'} and (bundle['kind'],bundle['stage'])==(kind,stage)
                and point['virtual']<732 and point['transactions']==1,'unexpected funding order or outstanding receipt')
        packets=bundle['packets']
        roles={self.source:stage} if kind=='wallet' else {self.outputs[k]:k for k in GROUPS[stage]}
        require(len(packets)==len(roles) and roles.keys().isdisjoint(self.owners)
                and roles.keys().isdisjoint(self.spent),'wrong count or reused source')
        ids={}
        for tx in packets:
            tid,signed=identity(tx,False)
            src,=progress.inputs(tx)
            require(src in roles and tid not in self.originals and tx['inputs'][0]['signatureScript']
                    and tx['version']==0 and tx['lockTime']==tx['gas']==0,'wrong or reused signed packet')
            label=roles.pop(src)
            if kind=='wallet':
                dest,change=tx['outputs']
                r=self.expected[stage]
                require(tx['subnetworkId']=='00'*20 and tx['payload']=='' and
                        dest['value']==r['allocationTargetSompi'] and dest['scriptPublicKey']==funding.script(r['address'])
                        and change['value']>0 and change['scriptPublicKey']==self.payer and self.payer in self.addresses,
                        'wallet target, change or amount mismatch')
            else:
                require(tx['subnetworkId']==progress.LIFECYCLE and len(tx['outputs'])==1
                        and carrier.raw(tx['payload']).startswith(GROUPS[stage][label]),'wrong model purpose')
            self.originals[tid]=dict(transactionId=tid,signedHash=signed,inputs=[src],tag=TAGS[kind])
            ids[tid]=signed
        require(not roles,'incomplete group')
        self.active=dict(kind=kind,stage=stage,parent=deepcopy(point),ids=ids,block=None)
        self.sealed=False

    def template(self,point,batch,body):
        a=self.active
        if a is None or a['block'] is not None:
            return
        ids=dict(identity(tx,False) for tx in body)
        require(a['parent']==point and len(ids)==len(body)==len(batch['transactions'])
                and a['ids']==ids=={v['transactionId']:v['signedHash'] for v in batch['transactions']},
                'unreviewed or split setup template')

    def carried(self,point,body,coins):
        a=self.active
        require(not self.sealed and a is not None and a['block'] is None and point['parent']==a['parent']['sink']
                and point['blue']>a['parent']['blue'] and point['daa']==a['parent']['virtual'],
                'wrong bridge block')
        self.sealed=True
        require({identity(tx,True) for tx in body}==set(a['ids'].items()) and len(body)==len(a['ids']),
                'incomplete or changed setup block')
        updates=deepcopy(coins)
        for tx in body:
            tid=identity(tx,True)[0]
            src,=self.originals[tid]['inputs']
            require(src not in self.owners and src not in self.spent,'holder or prior spend')
            self.spent.add(src)
            prior=updates.pop(src,None)
            if a['kind']=='wallet':
                require(prior is not None and prior['utxoEntry']['amount']>sum(o['value'] for o in tx['outputs'])
                        and tx['outputs'][1]['scriptPublicKey']==prior['utxoEntry']['scriptPublicKey'],
                        'untracked or redirected treasury')
            for i,o in enumerate(tx['outputs']):
                address=self.addresses.get(o['scriptPublicKey'])
                if address is None:continue
                k=f'{tid}:{i}'
                require(k not in updates and k not in self.owners and o['value']>0,'overlapping setup output')
                updates[k]=funding.coin(tid,i,o['value'],address,point['daa'])
        coins.clear()
        coins.update(updates)
        a['block']=deepcopy(point)
        self.sealed=False

    def accepted(self,point,report):
        a=self.active
        require(not self.sealed and a is not None and a['block'] is not None,'missing setup carrier')
        self.sealed=True
        rows=report['transactions']
        require(point['parent']==report['includedBlock']==a['block']['sink']
                and point['blue']>a['block']['blue'] and point['daa']<732 and point['transactions']==1
                and report['matchingSyncedPeers']==8 and report['resendAuthorized'] is False
                and report['notIncluded']==[] and len(rows)==len(report['included'])==len(a['ids'])
                and set(report['included'])==a['ids'].keys()
                and {r['transactionId']:r['signedHash'] for r in rows}==a['ids']
                and all(r['state']=='Accepted' and r['receipt']['acceptingBlock']==point['sink']
                        and r['receipt']['parent']==point['parent'] for r in rows),'setup receipt mismatch')
        if a['kind']=='wallet':
            tid,=a['ids']
            self.source=f'{tid}:1'
            label=a['stage']
            purpose=self.expected[label]['stage']
            if any(purpose in group for group in GROUPS.values()):
                require(purpose not in self.outputs,'repeated model source')
                self.outputs[purpose]=f'{tid}:0'
        if a['kind']=='model':
            a['accepted']=dict(blue=point['blue'],sink=point['sink'])
            self.review_point = a['accepted']
        self.stages.append(a)
        self.active=None
        self.sealed=False

    def detach(self):
        require(not self.sealed and self.active is None and len(self.stages)==54 and len(self.originals)==56
                and self.f.transaction==self.transaction and self.f.pool_transaction==self.pool,
                'incomplete private setup')
        del self.f.transaction,self.f.pool_transaction
        self.sealed=True
