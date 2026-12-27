"""One in-process, fail-closed supervisor for the approved private jobs.

External preflight supplies the authenticated fee inventory, protected outpoints,
live worker preparation, monitoring and activation. No I/O or signing here.
"""
from .scope import layout, ONE, source_plan
from copy import deepcopy
from functools import wraps
from hashlib import sha256
import time

from . import paid_provider as provider
from .paid_observer import Observer, GROUPS, parse, same, fee_check, w
from testnet12_tb1_trial_limits import SETUP_SECONDS, DRIVE_SECONDS
from testnet12_public_fence_preflight import require, digest64, uint
from testnet12_tb1_trial_paid import AWARD, packet_rows
from testnet12_tb1_trial_progress import verify_child

# Single next paid isolation, independent of public policy and ROLE-only trials.
STAGES = {
    'EXEC': ('registrationAndProgram', 'panelPayeeDirections'),
    'Original': ('original', 'supplierPublication'),
    'PANEL': ('providerClose',),
    'G14': ('selectedReplayAndResponsibility',),
    'Final': ('final',),
}


def sealed(method):
    @wraps(method)
    def check(self,*args,**kwargs):
        try:
            require(not self.failed,'supervision sealed')
            return method(self,*args,**kwargs)
        except BaseException:
            self.failed=True
            raise
    return check


def positive(n):
    return w.integer(n,'positive limit',1)


def budget(plan):
    # Deliberately do not project the old 321-output ROLE layout onto v4.
    m,f,l=plan['money'],plan['feeLimits'],plan['liability']
    dedicated=m['additionalTwoDedicatedGenesisInputFees']
    treasury=provider.funding.treasury
    require(set(dedicated)=={'modelBinding','initialCertificate'}
            and positive(dedicated['modelBinding'])<=treasury.BINDING_CAP
            and positive(dedicated['initialCertificate'])<=treasury.RECOVERY_CAP
            and sum(positive(n) for n in dedicated.values())<=5_554_025
            and all(w.integer(n,'external spending')==0 for n in
                    (m['sourceSpendSompi'],m['externalDepositSompi'],f['sourceProducerSpends'])),
            'dedicated or external spend exceeds authority')
    provider.check_model_budget(plan)
    require(36*positive(f['job36NonResponseCarrierFeePerInput'])==positive(f['jobOrdinaryFeeMaximumFor36'])
            and 2*positive(l['supplierResponseFeesMaxEach'])==positive(f['supplierTwoFeeUpperBound'])
            and 2*sum(positive(l[k]) for k in ('minerPerJob','selectedPanelPerJob','supplierPerJob'))
            ==positive(l['combinedTwoJobMaximum'])==positive(m['contingentTwoClaimLiability']),
            'shared limits differ')
    # Old MSKPDV02 plans may omit the shared limit. A declared limit must
    # always agree with the original three-slot request journal.
    require(('maximumRequestsTotal' not in plan or same(plan['maximumRequestsTotal'],3))
            and len(plan['jobs'])==layout(plan).jobs and all(positive(job['maximumSourceParentRequests'])==3
            and positive(job['selectedPanelSeats'])==1 for job in plan['jobs']),'wrong request or seat limits')
    positive(m['job40'])


class Supervisor:
    generation=5

    @property
    def single_job(self):
        return self.shape == ONE

    def __init__(self,*,started,candidate,plan_bytes,bindings,panel,protected,
                 requests,prepare,activate,funds,outer_guard=None):
        require(type(started) in (float,int) and 0<started<=time.monotonic(),'invalid original start')
        self.started=self._start=started
        self.outer=outer_guard
        self.driver=None
        self.prepare,self.activate,self.funds,self.requests=prepare,activate,funds,requests
        self.plan=parse(plan_bytes)
        from .first_window import enabled
        if enabled(self.plan):
            self.generation=1
        self.candidate=deepcopy(candidate)
        require(sha256(plan_bytes).hexdigest()==candidate['approvedPlanSha256']
                and digest64(candidate['genesis']) and self.plan['genesis']==candidate['genesis']
                and self.plan['manifestSha256']==candidate['profile'][2]
                and self.plan['consensusParams']==candidate['params']
                and self.plan['consensusSchedule']==candidate['schedule'],'unapproved fee plan')
        budget(self.plan)
        self.shape=layout(self.plan)
        self.protected={w.point(pt) for pt in protected}
        self.inventory=deepcopy(bindings)
        self.panel=deepcopy(panel)
        require(len(self.protected)==len(protected)==174 and len(self.inventory)==self.shape.fees and len(panel)==self.shape.jobs
                and self.protected.isdisjoint(self.inventory) and self.protected.isdisjoint(self.panel)
                and self.inventory.keys().isdisjoint(self.panel),'missing or overlapping finite funding inventory')
        self.failed=self.bound=self.checking=False
        self.count=0
        self.pending={}
        self.accepted=[{} for _ in range(self.shape.jobs)]
        self.inputs=set()
        self.members=set()
        self.blocks=set()
        self.awards={}
        self.refs={}
        self.total={'worker':0,'provider':0}
        self.reserved={'worker':0,'provider':0}

    @sealed
    def install_guard(self,guard):
        require(self.driver is None and not self.bound and callable(guard),'driver guard already installed')
        self.driver=guard

    @sealed
    def protect_role(self,owners):
        paid={f'{k}:{i}' for k,i in (*self.inventory,*self.panel)}
        require(not self.bound and len(owners)==128 and paid.isdisjoint(owners),'ROLE payment conflict')

    def _clock(self):
        now=time.monotonic()
        require(self._start==self.started and self._start<=now<self._start+(DRIVE_SECONDS if self.bound else SETUP_SECONDS),
                'expired preparation or session')

    @sealed
    def guard(self):
        self._clock()
        require(not self.checking and (callable(self.outer) or callable(self.driver)),
                'missing or recursive driver guard')
        require(not self.bound or not self.observer.failed,'observer sealed')
        self.checking=True
        try:
            for guard in (self.driver,self.outer):
                if guard is not None:
                    answer=guard()
                    require(answer is None or answer is True,'outer guard rejected')
            n=self.requests()
            require(uint(n) and self.count<=n<=3,'combined source request count changed or excessive')
            self.count=n
            self._clock()
            return True
        finally:
            self.checking=False

    def _selected(self,p):
        rounds=self.rounds
        require(rounds.point==p and rounds.fleet.fleet(synced=True)==p and
                digest64(p['sink']) and digest64(p['parent']) and p['sink']!=p['parent']
                and uint(p['blue']) and uint(p['daa']) and uint(p['virtual']) and p['daa']<=p['virtual']
                and rounds.committee['selectedTip']==p['sink'] and rounds.committee['selectedTipBlueScore']==p['blue']
                and rounds.committee['nowDaa']==p['daa'],'different selected parent or committee')

    def _coins(self,p,keys):
        self._selected(p)
        views=self.funds(deepcopy(p),tuple(sorted(keys)))
        require(len(views)==4 and set(views)<=set(self.rounds.fleet.ids),'four different selected funding observers required')
        for entries in views.values():
            coins={w.point(e['outpoint']):e['utxoEntry'] for e in entries}
            require(len(coins)==len(entries),'duplicate funding observation')
            for k in keys:
                coin=coins[k]
                g=self.grants[k]
                require(coin['isCoinbase'] is False and positive(coin['amount'])==g['output']['value']
                        and coin['scriptPublicKey']==g['output']['scriptPublicKey']
                        and w.integer(coin['blockDaaScore'],'funded DAA')==g['accepting_daa']<=p['daa'],
                        'changed selected fee input')
        self._selected(p)

    @sealed
    def at_cut(self,rounds,point):
        """Observe actual CHO child and each successor before worker preparation."""
        self.guard()
        g=rounds.generation
        if self.generation==1:
            from .first_window import initial
            require(not self.bound and rounds.predecessor is None and rounds.point==point
                    and rounds.committee['currentGeneration']==g and rounds.fleet.fleet(synced=True)==point
                    and rounds.fleet.after['genesis']==self.candidate['genesis']
                    and len(set(rounds.fleet.ids))==8 and list(rounds.fleet.epochs)==[0]*8,
                    'foreign initial fleet')
            joint=initial(rounds.fleet.after,rounds.committee,rounds.proposal,point)
            identity=([g[k] for k in ('assignment','authority','roleRound','startBlock')],
                      rounds.proposal,rounds.committee['initialRecovery'],list(rounds.fleet.ids))
            if not hasattr(self,'last_cut'):
                require(joint is None,'missed first preparation')
                self.scope=deepcopy(identity)
            else:
                require(same(identity,self.scope) and point['parent']==self.last_cut['sink']
                        and point['blue']>self.last_cut['blue'] and point['daa']>=self.last_cut['daa'],
                        'changed initial selection')
            self.last_cut=deepcopy(point)
            # The carrier already appears in the committee at inclusion.
            # The selected receipt and RoundCapture.joint arrive one child later.
            pending=getattr(self,'joint_inclusion',None)
            if pending is None:
                if joint is not None:
                    require(joint==point['sink'] and rounds.joint_block is None
                            and rounds.joint_assignment is None,'foreign initial inclusion')
                    self.joint_inclusion=joint
                return False
            require(digest64(joint) and pending==joint==point['parent']==rounds.joint_block
                    and rounds.joint_assignment==g['assignment'],'late or different initial Joint Ready')
            self.first_child=deepcopy(point)
            return True
        require(not self.bound and rounds.predecessor is None and g['generation']==5
                and rounds.fleet.fleet(synced=True)==point==rounds.point
                and rounds.committee['currentGeneration']==g and rounds.committee['selectedTip']==point['sink']
                and rounds.committee['selectedTipBlueScore']==point['blue']
                and rounds.committee['nowDaa']==point['daa']
                and rounds.fleet.after['genesis']==self.candidate['genesis']
                and len(set(rounds.fleet.ids))==8 and list(rounds.fleet.epochs)==[0]*8,
                'wrong selection before capital admission')
        identity=([g[k] for k in ('generation','assignment','authority','roleRound','startBlock','keysRegistered',
                   'signingAuthorized','stage','roleDeadlineExclusiveDaa')],rounds.proposal,list(rounds.fleet.ids))
        if not hasattr(self,'first_child'):
            require(point['parent']==g['startBlock'],'missing direct accepting child')
            self.first_child,self.scope=deepcopy((point,identity))
        else:
            prev=self.last_cut
            require(same(identity,self.scope) and point['parent']==prev['sink']
                    and point['blue']>prev['blue'] and point['daa']>=prev['daa'],
                    'changed selection during capital wait')
        self.last_cut=deepcopy(point)
        # Necessary lower bound ONLY for this isolated profile. Capital and
        # live accounting still require independent verification at bind.
        return point['daa']>=1454

    @sealed
    def bind(self,rounds,point):
        self.guard()
        require(not self.bound and not hasattr(self,'rounds') and rounds.predecessor is None
                and rounds.generation['generation']==self.generation and len(set(rounds.fleet.ids))==8
                and (rounds.joint_block if self.generation==1 else rounds.generation['startBlock'])
                    ==getattr(self,'first_child',point)['parent']
                and same(getattr(self,'last_cut',point),point)
                and rounds.fleet.after['genesis']==self.candidate['genesis'],'wrong or repeated opening')
        if getattr(rounds.fleet,'source_turns',False) is True:
            require(source_plan(self.plan) and self.generation==(1 if self.shape==ONE else 5)
                    and time.monotonic()<self.started+3000, 'unapproved or expired source turn preparation')
        self.rounds=rounds
        self._selected(point)
        inputs,options=self.prepare(rounds,deepcopy(point))
        require(same(inputs['plan'],self.plan) and same(inputs['candidate'],self.candidate)
                and inputs['cut']==point and inputs['committee']==rounds.committee
                and inputs['proposal']==rounds.proposal,'preparation changed selection or plan')
        prepared=w.assemble(**inputs)
        require(prepared[3]==self.inventory and len(set(inputs['confirmed']['nodes']))==4
                and self.protected.isdisjoint(self.inventory),'changed worker ownership or protected funding')
        self.roles=deepcopy(inputs['requirements']['roles'])
        self.observer=Observer(prepared=prepared,started=self.started,supervisor=self,
                               **{k:inputs[k] for k in ('source','candidate','committee','native','topology')},**options)
        self._inventory(inputs)
        self._coins(point,set(self.inventory))
        self.guard()
        commands=deepcopy(self.observer.commands)
        handles=tuple(self.activate(self.observer))
        require(len(handles)==len(commands)==len({positive(h.pid) for h in handles})==len(self.shape.order)
                and all(list(h.args)==cmd and h.poll() is None for h,cmd in zip(handles,commands,strict=True))
                and commands==self.observer.commands==self.observer.launched(),'worker activation unconfirmed')
        self.pids=tuple(h.pid for h in handles)
        self.observer.guard()
        self._selected(point)
        self.guard()
        self.bound=True
        return self.observer

    def _inventory(self,inputs):
        money=self.plan['money']
        fee=self.plan['feeLimits']
        require(self.inventory.keys().isdisjoint(self.panel) and self.protected.isdisjoint(self.panel)
                and sum(positive(v[4]) for v in self.inventory.values())==self.shape.amount(money),
                'unfunded or overlapping inventories')
        inventory = {**self.inventory, **self.panel}
        require(len(self.observer.jobs) == self.shape.jobs and len(inventory) == self.shape.inputs,
                'wrong number of active Jobs or duplicate grants')
        restricted={w.point(r) for r in [*inputs['protected'],*inputs['requirements']['protectedOutpoints'],
                                          *(h['bond'] for h in inputs['keys']['holders'])]}
        grants={}
        require(len({r[-1] for r in self.panel.values()})==1 and
                all(v[-1] not in {r[-1] for r in self.panel.values()} for k,v in inventory.items()
                    if k not in self.panel),'provider aliases a worker payer')
        entries={w.point(e['outpoint']):e['utxoEntry'] for e in inputs['views'][0]}
        for i,j in enumerate(self.observer.jobs):
            g=j.panel[2]
            k=w.point(g['point'])
            require(k in self.panel and k not in restricted and k not in grants and
                    b'G14SOWN2'+bytes.fromhex(k[0])+k[1].to_bytes(4,'big') not in inputs['aux']
                    and self.panel[k]==(i,'providerClose',0,positive(g['fee_cap']),
                                         positive(g['output']['value']),w.absolute(g['payer_seed']))
                    and g['fee_cap']<=fee['maxProviderCloseFeeEach'] and g['fee_cap']<g['output']['value'],
                    'unapproved or protected provider fee')
            grants[k]=deepcopy(g)
        for k,(slot,stage,index,cap,value,payer) in inventory.items():
            if k not in self.panel:
                require(k not in restricted and k in entries and slot in range(self.shape.jobs),
                        'protected or unobserved fee grant')
                coin=entries[k]
                grants[k]=dict(point=dict(transactionId=k[0],index=k[1]),
                                     output=dict(value=value,scriptPublicKey=coin['scriptPublicKey']),
                                     accepting_daa=coin['blockDaaScore'],payer_seed=payer,fee_cap=cap)
        require(len(grants)==self.shape.inputs,'missing or duplicate grants')
        for i,job in enumerate(self.observer.jobs):
            for stage in self._stages():
                groups=[job.fees[stage]] if stage!='G14' else [job.fees[p] for p in job.paths['G14']]
                approved={k for k,(slot,name,*_) in inventory.items() if slot==i and name in self._stages()[stage]}
                require(len(groups)==(3 if stage=='G14' else 1)
                        and all({w.point(g['point']) for g in group}==approved
                                and len(group)==len(approved)==len(AWARD if stage=='Award' else GROUPS[stage])
                                and all(same(grants[w.point(g['point'])],g) for g in group)
                                for group in groups),'worker fee owner or stage differs')

        # Publish the entire inspected set only after the last worker agrees.
        # This is an in-process handoff, never a replacement for selected ledger admission.
        self.inventory, self.grants = inventory, grants

    def _stages(self):
        if not self.observer.continuous or not source_plan(self.plan):
            return STAGES
        return dict(STAGES, Award=('award',))

    def _keys(self,i,purpose):
        return {k for k,(slot,stage,*_) in self.inventory.items() if slot==i and stage in self._stages()[purpose]}

    def _window(self,i,purpose,p,stage):
        role=self.roles[i]
        job=self.observer.jobs[i]
        deadline=role['quoteDeadline']+1 if purpose in ('Final','Award') else role['deadlineExclusive']
        if purpose in ('EXEC','Original','PANEL'):
            cur=self.rounds.generation
            require(self.rounds.predecessor is None and self.rounds.committee['currentGeneration']==cur
                    and cur['generation']==self.generation+i and cur['assignment']==job.assignment
                    and cur['authority']==job.authority and self.rounds.joint_assignment==cur['assignment']
                    and role['earliestServiceDaa']<=p['virtual'],'different current duty or missing joint Ready')
            clock=self.rounds.proposal['rounds']
            edge = getattr(self.rounds.fleet,'edge_current',None)
            if edge:
                require(same(edge,cur), 'different live generation')
                timing = (self.rounds.selected_exec_clock(p) if purpose=='EXEC' else
                          self.rounds.selected_panel_clock(p,self.accepted[i]['EXEC']))
                require(timing['due'] is (purpose!='Original') and timing['daa']==p['virtual']
                        and timing['blue']>p['blue'], 'wrong selected paid edge')
                if purpose=='PANEL':
                    require(job.panel_target==(p['sink'],timing['blue']), 'different PANEL target')
            if purpose=='Original':
                require(edge or p['blue']+1<clock['PANEL']['vssAndFreezeBlue'][5],'Original after PANEL')
            else:
                require(edge or p['blue']+1==clock[purpose]['vssAndFreezeBlue'][5],'wrong exact paid edge')
                deadline=min(deadline,clock[purpose]['releaseFromDaa'])
                if purpose=='EXEC':
                    deadline=min(deadline,role['window']['latestExecCloseDaa']+1)
                else:
                    require(clock['PANEL']['releaseFromDaa']==role['window']['panelReleaseDaa'],
                            'PANEL calendar mismatch')
                    deadline=min(deadline,job.panel[0])
        elif purpose=='Award':
            require(job.award and job.award['expected_producer_peer']==self.rounds.fleet.ids[0]
                    and stage['expected_producer_peer']==self.rounds.fleet.ids[0]
                    and job.reg['quote']['deadline']+1==deadline and 'Final' in self.accepted[i],
                    'different award watcher or missing Final')
        else:
            terms=stage['public_final' if purpose=='Final' else 'g14_approval']
            deadline=min(deadline,terms['deadlineExclusive'])
        require(p['virtual']<deadline,'expired worker or contract')
        return deadline

    @sealed
    def review(self,index,purpose,point,stage):
        self.guard()
        i=index
        require(self.bound and uint(i) and i<self.shape.jobs and i not in self.pending and i not in self.awards
                and len(self.accepted[i])<len(self._stages())
                and list(self._stages())[len(self.accepted[i])]==purpose,'wrong or repeated Job stage')
        self._selected(point)
        job=self.observer.jobs[i]
        require(not job.reviewed and same(job.stage_at(purpose,deepcopy(point)),stage),
                'unobserved or changed worker packet')
        deadline=self._window(i,purpose,point,stage)
        rows,ref=packet_rows(stage,purpose,point,self.candidate['genesis'],
                             self.accepted[i].get('EXEC'),self.refs.get(i),
                             producer=self.rounds.fleet.ids[0] if purpose=='Award' else None)
        require(self.members.isdisjoint(rows) and [m['tag'] for m in rows.values()]==(AWARD if purpose=='Award' else GROUPS[purpose])
                and job.pending==(purpose,point,rows,ref),'reused or foreign carrier')
        if purpose=='Original':
            require(int.from_bytes(ref[160:168],'big')==i and
                    all(other[:64]!=ref[:64] and other[64:96]!=ref[64:96] and other[-64:]!=ref[-64:]
                        for other in self.refs.values()),'duplicate or foreign claim')
        keys=self._keys(i,purpose)
        txs=stage['transactions']
        require(keys=={w.point(t['inputs'][0]['previousOutpoint']) for t in txs}
                and len(keys)==len(txs) and keys.isdisjoint(self.inputs),'fee owner, stage or input reused')
        self._coins(point,keys)
        amount=0
        for tx in txs:
            grant=self.grants[w.point(tx['inputs'][0]['previousOutpoint'])]
            fee_check(tx,grant)
            amount+=grant['output']['value']-tx['outputs'][0]['value']
        group='provider' if purpose=='PANEL' else 'worker'
        f=self.plan['feeLimits']
        limit=self.shape.jobs*(f['maxProviderCloseFeeEach'] if group=='provider' else 18*f['job36NonResponseCarrierFeePerInput'])
        require(self.total[group]+self.reserved[group]+amount<=limit,'shared fees exhausted')
        self.guard()
        self.inputs.update(keys)
        self.members.update(rows)
        self.reserved[group]+=amount
        self.pending[i]=(purpose,deepcopy(point),rows,ref,group,amount,deadline)
        return True

    @sealed
    def reconcile(self,index,old,row,result):
        self.guard()
        i=index
        require(self.bound and uint(i) and i in self.pending,'missing supervised reservation')
        purpose,p,rows,ref,group,amount,deadline=self.pending[i]
        self._selected(row)
        j=self.observer.jobs[i]
        require(j.reviewed and j.pending==(purpose,p,rows,ref),'changed approval')
        verify_child(p,old,transactions=old['transactions'])
        verify_child(old,row,transactions=row['transactions'])
        sink=old['sink']
        require(digest64(sink) and sink not in self.blocks and sink not in self.awards.values() and len({p['sink'],sink,row['sink']})==3
                and p['blue']<old['blue']<row['blue'] and old['daa']<deadline
                and old['transactions']>=1+len(rows) and result['includedBlock']==sink
                and result['matchingSyncedPeers']==8 and result['resendAuthorized'] is False
                and result['notIncluded']==[] and set(result['included'])==rows.keys()
                and len(result['included'])==len(rows)==len(result['transactions']),
                'wrong selected child, parent or receipt group')
        seen=set()
        for item in result['transactions']:
            k=item['transactionId']
            r=item['receipt']
            require(k not in seen and k in rows and item['state']=='Accepted' and r['transactionId']==k
                    and r['signedHash']==item['signedHash']==rows[k]['signedHash'] and r['parent']==sink
                    and r['sources']==[sink] and r['acceptingBlock']==row['sink']
                    and r['acceptingDaa']==row['daa'],'unconfirmed paid receipt')
            seen.add(k)
        self._selected(row)
        self.guard()
        if purpose=='Award':
            self.awards[i]=sink
        else:
            self.blocks.add(sink)
            self.accepted[i][purpose]=sink
        if purpose=='Original':
            self.refs[i]=ref
        self.reserved[group]-=amount
        self.total[group]+=amount
        del self.pending[i]
        return True
