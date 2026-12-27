"""One G5/G6 preparation per supervised restart. No standalone launch authority."""
from copy import deepcopy
from functools import wraps
import os
import time

import testnet12_tb1_edge_capture as capture
import testnet12_tb1_edge_lane as setup_lane
import testnet12_tb1_edge_model_gate as model_gate
import testnet12_tb1_edge_model_packets as model_packets
import testnet12_tb1_edge_payments as payments
import testnet12_tb1_edge_paid_inputs as funding
import testnet12_tb1_paired_holders as holder_records
import testnet12_tb1_paired_selection as selected_inputs
from testnet12_tb1_paired_wallet import Wallet
import testnet12_tb1_trial_local as local
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_paid_inputs import pin, out
from testnet12_tb1_edge_worker.paired_parent import Parent, _observe, require_profile, runtime
from testnet12_tb1_trial_fleet import Fleet
from testnet12_tb1_trial_progress import document, issue_once


def setup_inputs(drive):
    r = drive.root
    keys = ['recovery', *(f'bond-{i}' for i in range(4))]
    return dict(manifest=drive.session.manifest,plan=document(r/'funded-plan.json'),
                opening=document(r/'opening.json'),ready=document(r/'standby/accepted-7.json')['child'],
                sourceCommit=drive.fleet.after['build']['sourceCommit'],
                receipts={k:document(r/'initial'/f'{k}-receipt.json') for k in keys})


def step(fn):
    """Any interrupted interaction consumes this preparation, including a partial send."""
    @wraps(fn)
    def guarded(self,*args):
        require(not self.failed, 'reconcile interrupted paired preparation')
        self.failed=True
        self.check()
        result=fn(self,*args)
        self.check()
        self.failed=False
        return result
    return guarded


def submit(prep,point,stage,bundle):
    return _submit(prep,point,stage,bundle,turns=True)


def _submit(prep,point,stage,bundle,*,turns):
    fleet=prep.capture.fleet
    active=prep.lane.active
    require(prep.check() is True and local.HOST=='127.0.0.1' and prep.capture.native==fleet.after
            and fleet.after['network']=='devnet-1' and fleet.after['build']['sourceCommit']==model_gate.PIN
            and fleet.after['build']['privateIntegrationClock'] is True
            and fleet.after['build']['privateIntegrationConfig'] is True and fleet.source_turns is turns
            and len(fleet.peers)==len(set(map(id,fleet.peers)))==len(set(fleet.ids))==8
            and list(fleet.epochs)==[0]*8
            and prep.model_dir==prep.watch.root/'runtime/setup-model'
            and active['parent']==point and active['block'] is None and not prep.lane.sealed
            and active['kind']==bundle['kind']=='model' and active['stage']==stage==bundle['stage']
            and stage in model_gate.GROUPS and prep.hook.gate.active[0]==point,'not a new reviewed private model bundle')
    packets=deepcopy(bundle['packets'])
    ids=dict(setup_lane.identity(tx,False) for tx in packets)
    reviewed=prep.market.originals(stage)
    require(fleet.fleet(synced=True)==point and fleet.pending(point) is None and
            len(ids)==len(packets)==len(model_gate.GROUPS[stage]) and ids==active['ids']=={
                r['transactionId']:r['signedHash'] for r in reviewed.values()},
            'unrelated pool entry, split or changed original')
    doc=dict(version=1,genesis=fleet.after['genesis'],block=point['sink'],stage=stage,
             review=prep.market.pins[stage],funding=prep.report_pin,ids=ids)
    runtime.private(prep.model_dir)
    intent=prep.model_dir/(stage+'.dispatch.json')
    receipt=prep.model_dir/(stage+'.submitted.json')
    require(not os.path.lexists(intent) and not os.path.lexists(receipt),'reconcile prior intent')
    prep.lane.sealed=True
    encoded=funding.encoded(doc)
    runtime.exclusive(intent,encoded)
    require(intent.read_bytes()==encoded and prep.resources.consume_model(deepcopy(doc)) is True,
            'missing independent dispatch authorization')
    # No submission method for a partly sent group. The interrupted intent survives.
    for tx,tid in zip(packets,ids,strict=True):
        require(prep.check() is True and fleet.fleet(synced=True)==point
                and intent.read_bytes()==encoded and prep.market.originals(stage)==reviewed
                and setup_lane.identity(tx,False)==(tid,ids[tid]),'lost parent or changed review')
        reply=fleet.peers[0].call('submitTransaction',dict(transaction=tx,allowOrphan=False))
        require(reply['transactionId']==tid,'different submission reply')
    require(prep.check() is True and fleet.fleet(synced=True)==point,'changed parent during submission')
    runtime.exclusive(receipt,funding.encoded(dict(intent=funding.pin(doc),submitted=list(ids),accepted=False)))
    prep.lane.sealed=False

class _Preparation:
    def __init__(self,drive,watch,resources):
        self._profile()
        parent = self._parent(drive)
        fleet, rounds, owners = drive.fleet,drive.rounds,drive.balances.owners
        root = drive.root
        logs = root/'runtime'
        self.drive,self.watch,self.resources,self.rounds = drive,watch,resources,rounds
        self.guard,self.role_owners = drive.guard,owners
        self.parent=parent
        self.failed=True
        self.bound=False
        self.report=self.market=None
        self.model_dir=logs/'setup-model'
        require(type(parent) is self._parent_type and parent.drive is drive and parent.watch is watch
                and resources.watch is watch and resources.selected_inputs is None
                and watch.root==parent.root==root and root.resolve(strict=True)==root
                and type(fleet) is Fleet and fleet.source_turns is self._turns and rounds.fleet is fleet
                and not parent.used and not hasattr(drive,'prep') and not os.path.lexists(self.model_dir)
                and rounds.point==parent.reg['initial']==fleet.fleet(synced=True)
                and fleet.after['network']=='devnet-1' and local.HOST=='127.0.0.1'
                and fleet.after['build']['sourceCommit']==model_gate.PIN==parent.reg['source']
                and fleet.after['genesis']==parent.reg['genesis']==resources.plan['genesis']
                and self._plan(resources)
                and resources.plan['maximumRequestsTotal']==3, 'foreign or reused paired setup')
        self.check()
        self.originals=holder_records.Originals([root/f'holder-{i}' for i in range(8)],fleet.after['genesis'])
        self.capture=c=capture.Capture(fleet,setup_inputs(drive),resources.model_rows,resources.worker_rows,
                                       resources.owners,resources.plan_pin)
        require(resources.preflight(drive,c,parent.started) is True and
                c.expected==pin(c.plan)==pin(document(root/'paid-input-plan.json')), 'changed paid inventory')
        self.check()
        self.cli=self._wallet(watch,plan_pin=c.expected,other_reservations=lambda point:self.inputs.other_reservations(point))
        self.cli.preflight(drive,c,parent.started)
        self.book=payments.ReservationBook(logs/'setup-reservations',c,c.expected,self.originals,competing=self.cli.competing)
        self.wallet=payments.Payments(c,logs/'setup-wallet',cfg=drive.cfg,plan_pin=c.expected,
                  invoke=self.cli.invoke,state=self.book.state,reserve=self.book.reserve,guard=self.check)
        self.lane=setup_lane.Lane(fleet,c.plan,c.expected,drive.cfg['addresses'],owners)
        self.inputs=selected_inputs.SelectedInputs(self)
        resources.selected_inputs=self.inputs
        self.inputs._check(deepcopy(rounds.point))
        self.check()
        self.failed=False

    def check(self):
        parent=self._parent(self.drive)
        parent.live()
        self.guard()
        require(self.parent is parent and self.resources.watch is self.watch and self.drive.root==self.watch.root==parent.root and parent.watch is self.watch
                and self.watch.authority.started==parent.started and time.monotonic()<parent.started+3000
                and self.watch.authority.check_setup() and not self.watch.stopping.is_set()
                and not os.path.lexists(self.drive.permit),'revoked, late or outstanding setup permit')
        return True

    def views(self,point):
        held=[out(*x) for x in self.capture.plan['protected']]+self.cli.competing(deepcopy(point))
        return _observe(self.capture,point,held)

    @step
    def issue(self,point):
        f=self.capture.fleet
        require(not self.bound and self.rounds.point==point and point['transactions']==1
                and setup_lane.room(point,self.rounds) and f.fleet(synced=True)==point
                and self.lane.active is None and f.pending(point) is None,'no safe slot')
        if self.report is None:
            bundle=self.wallet.issue(point)
        else:
            stage=self.hook.gate.next_stage
            views=self.views(point)
            evidence=self.resources.model_original(stage,deepcopy(point),self.report_pin)
            self.check()
            bundle=self.market.prepare(point,stage=stage,views=views,**evidence)
            self.hook.before_carry(point,stage=stage,originals=self.market.originals(stage),terms=evidence['review']['terms'])
        self.check()
        require(f.fleet(synced=True)==point,'selected parent changed during setup')
        self.lane.arm(point,bundle)
        if self.report is not None:
            self._send(point,stage,bundle)

    @step
    def carried(self,point,block,coins):
        a=self.lane.active
        if a['kind']=='model':self.market.check_body(a['stage'],block)
        self.lane.carried(point,block['transactions'][1:],coins)

    @step
    def accept(self,point,receipts):
        a=self.lane.active
        self.lane.accepted(point,receipts)
        if a['kind']=='wallet':
            self.wallet.accept(point)
            if len(self.wallet.sealed)==49:
                self.report=self.wallet.finish(point)
                self.report_pin=pin(self.report)
                self.cli.finish(self.report)
                selected_inputs.completed(self)
                resources=self.resources
                gate=model_gate.EarlyModel(funded_point=point,native=self.capture.native,plan=resources.plan,peers=self.capture.fleet.ids,
                          opening=resources.opening,minimum=resources.minimum,report=self.report,report_pin=self.report_pin)
                self.hook=model_gate.ParentHook(gate,base_observe=resources.observe,guard=self.watch.guard)
                self.hook.attach(self.capture.fleet)
                self.model_dir.mkdir(mode=0o700)
                self.market=model_packets.Batches(gate,report=self.report,report_pin=self.report_pin,directory=self.model_dir)
            return False
        record=self.hook.after_carry(point,self.views(point)['history'])
        issue_once(self.model_dir/(a['stage']+'.accepted.json'),record)
        if self.hook.gate.next_stage is not None:return False
        require(self.rounds.point==point and point['daa']<732 and len(self.hook.gate.records)==5,
                'model admission incomplete')
        retained_model(self.market,self.hook.gate.records)
        self.lane.detach()
        self.check()
        return True


def retained_model(market,records):
    """Reopen all five original batches before handing capital to the paired workers."""
    directory=market.directory
    runtime.private(directory)
    native=market.session.native
    seen=set()
    last=-1
    require(set(market.pins)==set(records)==set(model_gate.GROUPS),'missing retained model stage')
    for stage,roles in model_gate.GROUPS.items():
        review=market.retained(stage,market.pins[stage])
        parent=review['point']
        ids={review['rows'][role]['transactionId']:review['rows'][role]['signedHash'] for role in roles}
        intent=dict(version=1,genesis=native['genesis'],block=parent['sink'],stage=stage,
                    review=pin(review),funding=market.report_pin,ids=ids)
        submitted=dict(intent=pin(intent),submitted=list(ids),accepted=False)
        record=records[stage]
        require(review['sourceCommit']==native['build']['sourceCommit'] and set(review['rows'])==set(roles)
                and len(ids)==len(roles) and seen.isdisjoint(ids)
                and last<parent['blue']<record['blue'] and record['daa']<model_gate.CLOSE
                and record['originals']==market.originals(stage)
                and pin(document(directory/(stage+'.dispatch.json')))==pin(intent)
                and pin(document(directory/(stage+'.submitted.json')))==pin(submitted)
                and pin(document(directory/(stage+'.accepted.json')))==pin(record),
                'different model dispatch, review or selected receipt')
        seen.update(ids)
        last=record['blue']
    require(len(seen)==7,'wrong number of model carriers')
    return seen


class Preparation(_Preparation):
    _parent_type = Parent
    _wallet = Wallet
    _turns = True

    def _profile(self):
        require_profile()

    def _parent(self, drive):
        require(not hasattr(drive,'first_parent'), 'foreign first setup')
        return drive.paired_parent

    def _plan(self, resources):
        return 'observation' not in resources.plan and len(resources.plan['jobs'])==2

    def _send(self, point, stage, bundle):
        submit(self,point,stage,bundle)
