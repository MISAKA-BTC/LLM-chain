"""Build G5/G6 resources under the live paired supervisor. No launch or independent permission."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import os
import secrets
import socket

import testnet12_tb1_paired_inventory as inventory
import testnet12_tb1_paired_review as model_review
import testnet12_tb1_trial_local as local
from testnet12_tb1_paired_model import save,read,reserve
from testnet12_tb1_paired_inputs import PINS
from testnet12_tb1_edge_worker import fee_overlap, worker_connection as wc, paid_runtime as rt
from testnet12_tb1_edge_worker.paired_parent import _observe,require_profile
from testnet12_tb1_edge_source import source,SOURCE_ONLY
from testnet12_public_fence_preflight import require as need
from testnet12_tb1_edge_runtime import eight_ports
from testnet12_tb1_trial_progress import document


def ballots(watch,wire,admission):
    """Only the four manifest seats from this private session may open voting journals."""
    def check():
        need(watch.guard() and watch.authority.check_setup(), 'revoked ballot custody')
    install_ballots(watch.root,wire,admission,check)


def install_ballots(root,wire,admission,check):
    directories=admission['ballotDirectories']
    need(directories==[str(root/f'node-{i+1}/ballot-journal') for i in range(4)]
         and not any(os.path.lexists(p) for p in directories)
         and admission['voteSlots']==inventory.packets.private_vote_slots()
         and sha256(wire).hexdigest()==admission['manifestSha256'], 'wrong or reused seat journals')
    exe=local.genesis.check_genesis_openssl()
    for i,directory in enumerate(directories):
        check()
        path=Path(directory)
        raw=read(path.parent/'keys/mad2-ballot.seed')
        start=inventory.BOND_START+(16+i)*inventory.KEY_WIDTH
        need(len(raw)==32 and local.genesis._derive_public_key(exe,raw)==wire[start:start+inventory.KEY_WIDTH], 'different voting seat')
        check()
        reserve(path)
        save(path/'signing.seed',raw)


def quotes(post, count=2):
    cap=post['max_reward_sompi']
    need(cap==444562014000 and rt.w.check_registration_amount(cap,post)==1778248056000,'changed isolated liability')
    return [dict(limits=dict(max_reward=cap,max_purchase_sompi=cap,min_out=1,max_purchase_units=10**18,
        max_lp_sompi=cap,max_lp_units=10**18),price_limits=dict(max_output_slippage_bps=500,max_purchase_impact_bps=10000))
        for _ in range(count)]

def spec(path,pin):
    return dict(path=str(path),sha256=pin)

def topology(drive,extra,*,source_turns,initial_scope=None):
    # The private G1 carrier and the shared CLI reader are mutually exclusive.
    from testnet12_tb1_edge_source import private_award_turn
    need(source_turns is True or initial_scope is None, 'scope without a source turn')
    shared = source_turns is True and not private_award_turn(initial_scope)
    need(type(source_turns) is bool and drive.fleet.source_turns is source_turns,
         'different producer handoff mode')
    cfg=eight_ports(drive.cfg,extra)
    root=drive.root
    node=Path(cfg['build']['directory'])/'bin'/local.NODE
    rows=[]
    for i in range(8):
        argv=document(root/f'runtime/node-{i+1}.json')['argv']
        flags = [arg for arg in argv if arg.partition('=')[0] in ('--palw-produce', SOURCE_ONLY)]
        expected = ['--palw-produce'] + ([SOURCE_ONLY] if shared else []) if i == 0 else []
        need(argv[0]==str(node) and flags==expected, 'wrong node or producer')
        rows.append(dict(argv=argv[1:],ports=wc.worker_ports(argv[1:],cfg['ports'][i])))
    return dict(node=rows,profile=cfg['profile'],tb1Generation=spec(cfg['extra'][1],cfg['extra'][2]))


class _Resources:
    def __init__(self,watch,inv,extra,funded):
        self.watch,self.inv,self.extra,self.funded=watch,inv,extra,funded
        for k in ('plan','model_rows','worker_rows','plan_pin','owners','opening'):
            setattr(self,k,getattr(inv,k))
        self.minimum=dict(weight=1,availableBlockUnits=1,availableSompi=quotes(inv.post, self.jobs)[0]['limits']['max_reward'])
        self.selected_inputs=self.review=None
        self.started=False
        self.connected=False

    def get_aux(self,point):
        return self.selected_inputs.get_aux(point)

    def other_reservations(self,point):
        return self.selected_inputs.other_reservations(point)

    def preflight(self,drive,capture,started):
        self._profile()
        parent = self._parent(drive)
        need(not self.started and parent.watch is self.watch and self.watch.root==drive.root
             and self.watch.guard() and self.watch.authority.check_setup()
             and self.watch.started==started==parent.started
             and callable(getattr(self.watch.authority,self._grant,None)), 'no independent paid approval provider')
        self.started=True
        i=self.inv
        r=drive.root
        n=drive.fleet.after
        logs=r/'runtime'
        need(i.plan_pin==capture.expected and i.plan['genesis']==n['genesis'] and capture.fleet is drive.fleet
             and i.admission_pin==wc.funding.pin(i.admission)
             and self._inventory(parent,i,r), 'different paid session inputs')
        self.top=topology(drive,self.extra,source_turns=self._turns,
                          initial_scope=i.plan['observation'] if self.jobs==1 and self._turns else None)
        raw=self.raw=rt.w.encode(i.plan)
        b=drive.cfg['build']
        def binary(name):
            return spec(Path(b['directory'])/'bin'/name,b['outputs'][name]['sha256'])
        self.candidate=c=dict(genesis=n['genesis'],profile=drive.cfg['profile'],sourceCommit=b['commit'],
             params=n['consensusParamsId'],schedule=n['consensusScheduleId'],approvedPlanSha256=rt.digest(raw),
             tb1Generation=self.top['tb1Generation'],nodeBinary=binary(local.NODE),cliBinary=binary('misaka'))
        for index in range(8):
            rt.w.arg_prefix(c,n,self.top,index)
        path=logs/'paid-topology.json'
        save(path,rt.w.encode(self.top))
        save(logs/'approved-paid-plan.json',raw)
        self.launch=dict(genesis=c['genesis'],sourceCommit=b['commit'],nodeBinary=c['nodeBinary'],workerBinary=c['cliBinary'],
            clock=dict(mode='accelerated',command=str(r/'run/clock')),topology=spec(path,rt.digest(read(path))),
            releaseProfileSha256=rt.digest(read(Path(c['profile'][3]))),tb1Generation=c['tb1Generation'],workers=[],
            sourceProducer=0,sourceDirectory=source(r,self.funded)['sourceDirectory'])
        self.launch=wc.launch_identity(self.launch,n,c['profile'],document(r/'connected.json')['originMs'])
        for part in ('base','frame'):
            name='smol-'+part+'.borsh'
            data=read(r/'job-inputs'/name)
            need(rt.digest(data)==PINS[part],'changed paired input')
            save(r/name,data)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0))
            panel='127.0.0.1:'+str(sock.getsockname()[1])
        self.static=dict(root=r,candidate=c,native=n,topology=self.top,plan=i.plan,source=i.source,
            keys=i.keys,worker_wallets=i.wallets,nonces=[secrets.token_bytes(32) for _ in range(self.jobs)],
            panel_archive=panel,clock=i.clock,post=i.post)
        wc._check_source(self.static,drive.session.manifest,raw,self.launch,capture.plan)
        ballots(self.watch,drive.session.manifest,i.admission)
        return True

    def model_original(self,stage,point,report_pin):
        if self.review is None:
            self.review=model_review.Review(self.selected_inputs.prep,self.inv,self.selected_inputs.prep.cli)
        return self.review.prepare(stage,point,report_pin)
    def consume_model(self,doc):return self.review.consume(doc)

    def observe(self,point):
        p=self.selected_inputs.prep
        get=fee_overlap.selected_views(p.capture,read=_observe,get_aux=self.get_aux,other_reservations=self.other_reservations)
        return dict(get(point),quotes=quotes(self.inv.post, self.jobs))
    def committee(self,index,point):
        p=self.selected_inputs.prep
        need(type(index) is int and index in range(self.jobs) and p.rounds.point==point==p.capture.fleet.fleet(synced=True)
             and p.rounds.generation['generation']==self.generation+index,'different selected generation')
        return deepcopy(p.rounds.committee)

    def connection(self,point,report_pin):
        p=self.selected_inputs.prep
        a=self.watch.authority
        need(self.started and not self.connected and p.bound and p.check() and p.report_pin==report_pin and p.report['status']=='CONFIRMED'
             and p.drive.root==self.watch.root and p.capture.expected==self.plan_pin
             and p.rounds.point==point and p.hook.gate.next_stage is None,'unconfirmed worker handoff')
        self.connected=True
        req=wc.RequestCount(p.drive.root,self.launch['sourceDirectory'],p.capture.native['genesis'])
        funds=wc.FeeViews(p.capture.fleet,p.capture.plan,p.report,report_pin)
        bridge,owner=wc.connection(point=point,report_pin=report_pin,report=p.report,funding_plan=p.capture.plan,
            started=a.started,plan_bytes=self.raw,static=self.static,manifest=p.drive.session.manifest,launch_base=self.launch,
            final_node=0,model_rows=self.model_rows,verified_public=self.inv.public,observe=self.observe,
            selected_committee=self.committee,requests=req,funds=funds,outer_guard=self.watch.guard)
        scope=rt.independent_scope(bridge,owner)
        need(req()==0 and self.watch.guard() and a.check_setup()
             and read(p.drive.root/'runtime/approved-paid-plan.json')==self.raw
             and rt.same(self.inv.plan,rt.parse(self.raw)) and p.report['confirmed']['genesis']==p.capture.native['genesis']
             and all(read(p.model_dir/(s+'.cli/dispatch-consumed.json'))==read(p.model_dir/(s+'.dispatch.json'))
                     for s in model_review.g.GROUPS), 'changed model receipts or mismatched grant')
        directory,grant_pin=getattr(a,self._grant)(bridge=bridge,owner=owner)
        need(req()==0 and self.watch.guard() and a.check_setup() and scope==rt.independent_scope(bridge,owner)
             and rt.digest(read(directory/'approval.json'))==grant_pin, 'changed or revoked approval')
        return bridge,owner,directory,grant_pin


class Resources(_Resources):
    jobs, generation, _turns = 2, 5, True
    _grant = 'approve_pair'

    def _profile(self):
        require_profile()

    def _parent(self, drive):
        need(not hasattr(drive, 'first_parent'), 'foreign first owner')
        return drive.paired_parent

    def _inventory(self, parent, item, root):
        return ('observation' not in item.plan and len(item.plan['jobs']) == 2
                and rt.same(inventory._snapshot(item),document(root/inventory.RECORD)))
