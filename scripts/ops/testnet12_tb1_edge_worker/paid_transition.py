"""One-use Supervisor.prepare for the first paid opening of an isolated eight-peer trial.

Reads only public RoundCapture documents. All live reads, CLI inspection and
worker activation belong to the parent. No signing, launch, or fallback.
"""
from .scope import layout
from copy import deepcopy

from inspect import signature
from testnet12_tb1_trial_rounds import accepted_records, check_handover_body
from . import paid_provider as provider, first_window
from .paid_observer import parse, same, w
from .paid_supervisor import Supervisor
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_trial_progress import document
import testnet12_tb1_continuous_audit as audit

funding = provider.funding
DYNAMIC = {'cut','proposal','predecessor','committee','confirmed','views','aux','model','capital','quotes','first_allocations'}


def selected(rounds, point, peers, native, *, plan):
    first=first_window.enabled(plan)
    fleet=rounds.fleet
    require(same(fleet.fleet(synced=True),point) and same(rounds.point,point)
            and list(fleet.ids)==peers and len(set(peers))==8 and same(list(fleet.epochs),[0]*8)
            and same(fleet.after,native) and rounds.predecessor is None
            and same(rounds.committee['currentGeneration'],rounds.generation)
            and (digest64(first_window.initial(native,rounds.committee,rounds.proposal,point)) if first else
                 rounds.generation['generation']==5 and point['daa']>=1454
                 and rounds.generation['execWindow']['jointReadyBlock'] is None)
            and rounds.committee['selectedTip']==point['sink'] and digest64(point['sink']),
            'changed, premature or late paid opening')


def predecessor(rounds, point, history):
    """Run the native Python handover checks again on the same selected funding history."""
    root=rounds.directory
    native=rounds.fleet.after
    chain=audit.Selected(history)

    def capture(name):
        row=document(root/name)
        cut=row['selected']
        v=row['committee']
        require(row['genesis']==native['genesis'] and row['peers']==list(rounds.fleet.ids)
                and same(row['importEpochs'],list(rounds.fleet.epochs)) and v['network']=='devnet-1'
                and cut['sink']==v['selectedTip'] and v['nowDaa']==cut['daa']==chain.daa(cut['sink'])
                and cut['blue']==v['selectedTipBlueScore']==chain.blue(cut['sink']),
                'different handover observers or selected committee')
        snap=document(root/f"view-{chain.blue(cut['sink'])}.json")
        require(same(snap['row'],cut) and same(v,snap['view']), 'committee not retained on selected path')
        return row

    cert=capture('generation-4-certified.json')
    opened=capture('generation-5-start.json')
    live=point
    point=opened['selected']
    original=opened['committee']['currentGeneration']
    at_tip=document(root/f"view-{live['blue']}.json")
    require(original['startBlock']==point['parent'] and point['blue']<=live['blue']
            and chain.cuts[live['blue']]==live['sink']==history['blocks'][-1]['header']['hash']
            and chain.daa(live['sink'])==live['daa']
            and same(at_tip['row'],live) and same(at_tip['view'],rounds.committee),
            'different opening or final observation')
    prior=point
    # Selected validates each parent hash and strict Blue progression. A
    # merge may advance by more than one score in a single selected step.
    for b in chain.cuts:
        if b <= point['blue']:
            continue
        step=document(root/f'view-{b}.json')
        cut,v=step['row'],step['view']
        g=v['currentGeneration']
        require(cut['parent']==prior['sink'] and cut['blue']==b and chain.cuts.get(b)==cut['sink']==v['selectedTip']
                and cut['daa']==chain.daa(cut['sink'])==v['nowDaa'] and v['selectedTipBlueScore']==b
                and v['network']=='devnet-1' and g['execWindow']['jointReadyBlock'] is None
                and all(same(g[k],original[k]) for k in ('generation','assignment','authority','roleRound','startBlock',
                        'keysRegistered','signingAuthorized','stage','roleDeadlineExclusiveDaa')),
                'different selected duty during capital wait')
        prior=cut
    previous=cert['committee']['currentGeneration']
    records=opened['records']
    require(same(prior,live) and original['execWindow']['jointReadyBlock'] is None
            and same(opened['proposal'],rounds.proposal) and previous['generation']==4
            and previous['stage']=='WaitingForService' and previous['signingAuthorized'] is False
            and previous['keysRegistered']==4 and len(records)==6
            and cert['selected']['sink'] in (records[4]['selectedBlock'],chain.accepted[records[4]['txid']])
            and previous['successor']['certificateBlock']==records[4]['selectedBlock']
            and previous['successor']['authority']!=previous['authority']
            and point['sink']==chain.accepted[records[5]['txid']] and records[5]['selectedBlock']==point['parent'],
            'not the original certified G4 to G5 transition')
    for i,(tag,r) in enumerate(zip(['TB1KEY02']*4+['TB1HCR01','TB1CHO01'],records,strict=True)):
        tid=audit.digest(r['txid'])
        b=chain.blue(r['selectedBlock'])
        child=chain.accepted[tid]
        require(chain.blocks[child]['verboseData']['selectedParentHash']==r['selectedBlock'] and chain.transaction_count(r['selectedBlock'])==2,
                'missing direct singleton handover acceptance')
        packet=document(root/f'body-{b}.json')
        receipt=document(root/f'receipts-{b}.json')
        child_point=document(root/f'view-{chain.blue(child)}.json')['row']
        check_handover_body(packet['block'], chain.blocks[r['selectedBlock']], r['selectedBlock'], child)
        require(child==child_point['sink']
                and child_point['daa']==chain.daa(child) and child_point['blue']==chain.blue(child)
                and same(accepted_records(packet,receipt,child_point),[(tag,r)])
                and (i!=4 or same(cert['acceptedAt'],child_point)) and (i!=5 or same(child_point,point)),
                'different selected handover receipt')
    actual=audit.successor(chain,rounds.manifest,native,original,previous,records,set(),
                           cert['selected']['sink'],point['sink'],accepted_at=cert['acceptedAt'])
    require(same(actual,rounds.proposal),'successor schedule or seats changed')
    return previous


class Prepare:
    """Construct once from an independently approved plan and an already funded checkpoint."""
    def __init__(self,*,static,launch_base,final_node,model_rows,panel,verified_public,cwd,
                 funding_plan,report,report_pin,observe,inspect_authority,selected_committee,read_commands):
        require('transaction' in signature(accepted_records).parameters,'ordinary paid RoundCapture not loaded')
        self.static=deepcopy(static)
        require(not DYNAMIC.intersection(static) and 'roles' not in static['requirements'],
                'do not preload selected values or predicted roles')
        native=static['native']
        candidate=static['candidate']
        ident={k:native[k] for k in ('network','genesis','consensusParamsId','consensusScheduleId')}
        ident['sourceCommit']=native['build']['sourceCommit']
        require(native['build']['privateIntegrationClock'] is True
                and candidate['sourceCommit']==provider.COMMIT==ident['sourceCommit']
                and same(ident,funding_plan['identity']) and len(set(funding_plan['peers']))==8
                and funding.pin(report)==report_pin and report['status']=='CONFIRMED'
                and funding.pin(funding_plan)==report['planSha256'], 'wrong source or unconfirmed funding checkpoint')
        self.funding_plan,self.report=deepcopy((funding_plan,report))
        self.report_pin=report_pin
        self.base=deepcopy(launch_base)
        self.final_node=final_node
        self.observe,self.inspect=observe,inspect_authority
        self.options=dict(model_rows=deepcopy(model_rows),panel=deepcopy(panel),verified_public=deepcopy(verified_public),
                          cwd=cwd,selected=selected_committee,read_commands=read_commands)
        self.used=False
        self.owner=None

    def supervisor(self, *, activate, **kwargs):
        require(self.owner is None and not self.used,'already associated with a supervisor')
        require(callable(activate), 'explicit parent activation required')
        self.launch=activate
        self.bundle=None
        owner=Supervisor(**kwargs,prepare=self,activate=self._activate)
        require(owner.candidate==self.static['candidate'] and same(owner.plan,self.static['plan'])
                and owner.panel==self.options['panel'],'different supervisor/worker inventory, plan or candidate')
        self.owner=owner
        return owner

    def _activate(self,observer):
        require(self.bundle is not None and self.owner.observer is observer and not self.owner.bound,
                'missing, foreign or reused worker preparation')
        guard,files,manifest,commands,provider_input=self.bundle
        self.bundle=None
        guard()
        require(commands==observer.commands and all(files[p]==raw for p,raw in observer.files.items())
                and len(files)==len(observer.files)+1+layout(self.owner.plan).jobs,'changed worker or provider preparation')
        return self.launch(observer,files=files,worker_manifest=manifest,provider_input=provider_input)

    def __call__(self,rounds,point):
        require(not self.used and self.owner is not None and self.owner.rounds is rounds,'unbound or repeated prepare')
        self.used=True
        inputs=deepcopy(self.static)
        peers=self.funding_plan['peers']
        first=first_window.enabled(inputs['plan'])
        pinned=deepcopy((rounds.committee,rounds.proposal))

        def guard():
            require(self.owner.guard() is True and same(pinned,(rounds.committee,rounds.proposal)),
                    'selection changed during preparation')
            selected(rounds,point,peers,inputs['native'],plan=inputs['plan'])

        guard()
        live=self.observe(deepcopy(point))
        if first:
            inputs['first_allocations']=live.pop('first_allocations')
        require(set(live)=={'history','peers','aux','model','capital','quotes'},'missing or ambiguous live inputs')
        guard()
        history=live['history']
        (confirmed,views),(provider_confirmed,provider_views)=provider.reselect(
            self.funding_plan,self.report,self.report_pin,history,live['peers'],point,
            shape=layout(inputs['plan']), opening=document(rounds.directory.parent.parent/'opening.json')['point']['sink'])
        require(hasattr(self.owner,'first_child') and same(self.owner.last_cut,point),'missing original cut')
        if first:
            require(same(self.owner.first_child,point),'missed Joint Ready child')
            first_window.opening(rounds,point,history)
            previous=None
        else:
            require(same(self.owner.first_child,document(rounds.directory/'generation-5-start.json')['selected']),
                    'missing original opening observation')
            previous=predecessor(rounds,point,history)
        inputs.update(cut=deepcopy(point),committee=pinned[0],proposal=pinned[1],
                      predecessor=previous,confirmed=confirmed,views=views,
                      **{k:deepcopy(live[k]) for k in ('aux','model','capital','quotes')})
        inputs['requirements']['roles']=w.ordinary_roles(
            **{k:inputs[k] for k in ('plan','source','predecessor','committee','cut','proposal','aux','native','clock','post')})
        prepared=w.assemble(**inputs)
        require(prepared[3]==self.owner.inventory and len(prepared[3])==layout(inputs['plan']).fees,
                'funding changed before miner inspection')
        guard()
        files,_,argv,_=prepared
        output=self.inspect(dict(files),[*argv,'--inspect-authority'])
        require(type(output) is bytes and 0<len(output)<=16<<20,'native miner inspection output required')
        inspection=parse(output)
        guard()
        followers=w.followers(prepared,inspection,self.base,inputs['candidate'],inputs['native'],
                              inputs['topology'],peers[0],final_node=self.final_node)
        options=provider.options(inputs,prepared,**self.options,manifest=rounds.manifest,
                                 confirmed=provider_confirmed,views=provider_views,
                                 followers=followers,inspection=inspection)
        guard()
        # Observer.files contains miner/followers, not the provider documents.
        files,manifest,commands=deepcopy(followers)
        require(set(files).isdisjoint(options['panel_files']) and len(options['panel_files'])==1+layout(inputs['plan']).jobs,
                'missing or conflicting provider files')
        files.update(options['panel_files'])
        self.bundle=(guard,files,manifest,commands+[list(options['panel_argv'])],provider.inspection_input(options))
        return inputs,options
