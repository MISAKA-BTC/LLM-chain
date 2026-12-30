"""Read-only adapter for worker_path.followers and PairCuts. No launch, RPC or signing."""
from .scope import layout, ONE, source_plan, FIRST
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
from pathlib import Path
import json
import os
import stat
import time

from . import worker_path as w
from testnet12_tb1_trial_limits import DRIVE_SECONDS
from testnet12_public_fence_preflight import require, unique_object, uint, digest64
from testnet12_tb1_trial_paid import AWARD, packet_rows

GROUPS = {
    'EXEC': ['TB1EXC01','FOW1MP01','TB1PAY01','TB1PAY01','TB1PAY01'],
    'Original': ['TB1ORG01','MOE2REF2','FOW1PR01','G14SUP02'],
    'PANEL': ['TB1PNC01'],
    'G14': ['TB1RPL01','MOE2REF1','G14LOT01'],
    'Final': ['FOW1FN01','MOE2REF1','TB1QFW01'],
}
DOMAIN = b'MISAKA/PALW/FOW1/registered-hex64/paid/v4'
TOKENIZER = b'MISAKA/PALW/BASE0/TOKENIZER/V1\0\0'


def parse(raw):
    def invalid(value):
        raise ValueError('invalid JSON constant')
    return json.loads(raw.decode('utf-8'),object_pairs_hook=unique_object,parse_constant=invalid)


def same(a,b):
    return w.encode(a)==w.encode(b)


def blob(raw):
    return blake2b(raw).hexdigest()


def journal_digest(raw):
    # signing_journal::digest(&Vec<u8>), a compact JSON array of decimal bytes.
    data=json.dumps(list(raw),separators=(',',':')).encode()
    return blob(b'MISAKA/local-signing-journal/v1'+len(data).to_bytes(8,'big')+data)


def registration_path(output,genesis,assignment,cwd,job,files):
    state=blake2b(b'MISAKA/miner/local-registration/v1')
    fields=[bytes.fromhex(genesis),bytes.fromhex(assignment),os.fsencode(cwd),
            os.fsencode(Path(job['mine_request']).parent.resolve(strict=True))]
    for field in fields+[files[Path(job[k])] for k in ('request','mine_request','panel_signers')]:
        state.update(len(field).to_bytes(8,'big'))
        state.update(field)
    return output.with_name('.palw-registration-'+state.hexdigest()+'.json')


def successor_path(output):
    return output.with_name('.palw-successor-'+blob(os.fsencode(output.name))+'.json')


def bond(value):
    return bytes.fromhex(value['transactionId'])+value['index'].to_bytes(4,'little')


def actor(key):
    return sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+key).hexdigest()


def token_commitment(raw):
    return blake2b(len(raw).to_bytes(8,'little')+raw,key=TOKENIZER).hexdigest()


def metadata(row):
    return (row.st_dev,row.st_ino,row.st_size,row.st_mtime_ns,row.st_ctime_ns,row.st_nlink)


class Pins:
    """Only public source material and CLI output. Pin identities as well as bytes."""
    def __init__(self):
        self.pins={}

    def read(self,path,limit=64<<20,*,optional=False,links=1):
        require(path.is_absolute() and path.resolve()==path,'noncanonical worker path')
        try:
            fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        except FileNotFoundError:
            require(optional and path not in self.pins,'required or retained worker file missing')
            return None
        with os.fdopen(fd,'rb') as stream:
            start=os.fstat(fd)
            require(stat.S_ISREG(start.st_mode) and start.st_nlink==links and 0<start.st_size<=limit,
                    'unexpected worker file type, link count or size')
            raw=stream.read(start.st_size+1)
            sig=metadata(start)
            require(len(raw)==start.st_size and sig==metadata(os.fstat(fd))==metadata(path.lstat()),
                    'worker file changed during read')
        pin=(sig,sha256(raw).digest())
        require(self.pins.setdefault(path,pin)==pin,'worker original replaced or changed')
        return raw

    def guard(self):
        # On Darwin the kernel can reject symlinks in every directory component.
        # Use a fresh descriptor for each group, never a cache across guard calls.
        if not hasattr(os, 'O_NOFOLLOW_ANY') or len(self.pins) < 8:
            return self._individual_guard()
        groups = {}
        for path, (signature, _) in self.pins.items():
            groups.setdefault(path.parent, []).append((path.name, signature))
        for parent, entries in groups.items():
            fd = os.open(parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW_ANY)
            try:
                for name, signature in entries:
                    row = os.stat(name, dir_fd=fd, follow_symlinks=False)
                    require(stat.S_ISREG(row.st_mode) and metadata(row) == signature,
                            'retained input or output changed')
                require(parent.resolve(strict=True) == parent and os.path.samestat(os.fstat(fd), parent.lstat()),
                        'retained directory changed')
            finally:
                os.close(fd)

    def _individual_guard(self):
        for path,(signature,_) in self.pins.items():
            require(path.resolve()==path and metadata(path.lstat())==signature,'retained input or output changed')


def fee_check(tx,grant):
    inp,=tx['inputs']
    out,=tx['outputs']
    sig=bytes.fromhex(inp['signatureScript'])
    require(same(inp['previousOutpoint'],grant['point']) and len(sig)==7226 and any(sig)
            and uint(inp['sigOpCount']) and inp['sigOpCount']==1 and uint(out['value']) and out['value']>0
            and out['scriptPublicKey']==grant['output']['scriptPublicKey']
            and uint(grant['fee_cap']) and uint(grant['output']['value'])
            and 0 < grant['output']['value']-out['value'] <= grant['fee_cap'],'fee source, cap or change differs')


class Observer:
    """Construct before launching, from approved in-memory worker inputs. No authority file reads."""
    def __init__(self, *, prepared, followers, inspection, source, committee, candidate, native, topology,
                 panel_argv, panel_files, cwd, started, supervisor, launched, selected):
        files,manifest,commands=deepcopy(followers)
        prepared=deepcopy(prepared)
        initial,miner,argv,bindings=prepared
        shape=layout(getattr(supervisor, 'plan', {}))
        require(len(commands)==len(manifest['workers'])==shape.workers and len(bindings)==shape.fees and
                manifest['workers'][0]==miner and commands[0]==argv and
                all(files[p]==raw for p,raw in initial.items()),'inconsistent worker preparation')
        # Reuse the normal constructor rather than interpreting arbitrary command lines.
        workers=manifest['workers']
        award=parse(files[Path(workers[5]['request']['path'])])
        peer=award['operation']['source_authority']['expected_producer_peer']
        expected=w.followers(prepared,inspection,dict(manifest,workers=[]),candidate,native,topology,
                             peer,final_node=workers[4]['node'])
        require(expected==(files,manifest,commands),'reviewed worker argv and requests disagree')
        self.files=files
        self.genesis=candidate['genesis']
        self.params=candidate['params']
        self.schedule=candidate['schedule']
        self.pins=Pins()
        self.cwd=str(Path(cwd).resolve(strict=True))
        self.root=Path(miner['outbox'])
        self.started=started
        self.supervisor=supervisor
        self.launched=launched
        self.selected=selected
        self.failed=False
        self.commands=commands+[list(panel_argv)]
        series_path=Path(miner['manifest']['path'])
        series=parse(files[series_path])
        rows=series['assignments']
        current=committee['currentGeneration']
        generation=w.integer(current['generation'],'generation',1)
        self.first_authority=current['authority']
        self.ordered = manifest.get('clock') == {'mode':'wall'}
        successor = dict(successor_of=self.first_authority)
        if self.ordered:
            require(generation == 1 and shape.jobs == 2,'ordered initial pair required')
            accepted = parse(files[Path(rows[0]['request'])])['accepted']
            successor = w.ordered_selector(supervisor.plan,source,self.first_authority,accepted)
        else:
            require(getattr(supervisor,'plan',{}).get('observation') != FIRST,'initial pair requires ordinary clock')
        require(source['genesis']==series['genesis']==self.genesis and len(source['jobs'])==len(rows)==shape.jobs and
                rows[0]['assignment']==current['assignment'] and (shape==ONE or rows[1]['assignment']==successor)
                and all(j['shared_exec'] is False and 'producer_rpc' not in j for j in rows)
                and commands[0]==w.miner_command(w.arg_prefix(candidate,native,topology,0),miner,self.ordered),
                'different launch or selector')
        # The provider is independent of the eleven worker_path commands.
        prefix=panel_argv[:-9]
        flags=panel_argv[-9:]
        require(prefix in [w.arg_prefix(candidate,native,topology,i) for i in range(8)]
                and [flags[0],*flags[1::2]]==['serve-paid-panel-archives','--listen','--received-material-dir','--provider-seed','--close-authority']
                and all(j['panel_archive_provider']==flags[2] for j in rows),'unexpected provider command')
        self.archives=Path(w.absolute(flags[4]))
        w.absolute(flags[6])
        authority=Path(w.absolute(flags[8]))
        provider=parse(panel_files[authority])
        require(set(provider)=={'genesis','entries'} and provider['genesis']==self.genesis
                and len(provider['entries'])==shape.jobs,'missing finite PANEL grants')
        panel=[]
        reserved=set(bindings)
        for j,g in zip(rows,provider['entries'],strict=True):
            require(set(g)=={'assignment','funding','watch_until_daa'} and j['assignment']==g['assignment']
                    and uint(g['watch_until_daa']) and g['watch_until_daa']>0,'wrong PANEL assignment')
            path=authority.parent/g['funding']
            w.absolute(str(path))
            raw=panel_files[path]
            fee=parse(raw)
            k=w.point(fee['point'])
            require(k not in reserved and digest64(k[0]),'repeated PANEL funding')
            reserved.add(k)
            panel.append((g['watch_until_daa'],blob(raw),fee))
        self.binding=dict(version=1,genesis=self.genesis,manifest=journal_digest(files[series_path]),cwd=self.cwd,jobs=[
            dict(assignment=j['assignment'],minerPath=j['mine_request'],provider=j['panel_archive_provider'],
                 registration=journal_digest(files[Path(j['request'])]),miner=journal_digest(files[Path(j['mine_request'])]),
                 signers=journal_digest(files[Path(j['panel_signers'])])) for j in rows])
        if self.ordered:
            self.binding['afterSelectedFinal']=True
        # Only a fresh award plan has an award continuation. Inspection
        # scopes stop at their original cut even if a worker wrote a packet.
        self.continuous = getattr(supervisor.rounds.fleet,'source_turns',False) is True
        require(not self.continuous or source_plan(supervisor.plan),
                'source turns cannot extend an inspection scope')
        self.jobs=tuple(Job(self,i,generation+i,j,workers[1+5*i:6+5*i],deepcopy(source),
                            deepcopy(inspection['jobs'][i]),panel[i]) for i,j in enumerate(rows))
        require(not os.path.lexists(self.root/'miner-series-authority.json') and
                all(not os.path.lexists(p) for job in self.jobs for paths in job.paths.values() for p in paths),
                'fresh output paths required before launch')

    def guard(self):
        require(not self.failed and 0<self.started<=time.monotonic()<self.started+DRIVE_SECONDS,
                'sealed or expired worker session')
        require(self.launched()==self.commands and self.supervisor.guard() is True,
                'worker argv changed or shared supervision refused')
        self.pins.guard()
        for job in self.jobs:
            if job.replay_path:
                require([p for p in job.paths['G14'] if os.path.lexists(p)]==[job.replay_path],
                        'additional or missing selected replay output')
        return True


def checked(method):
    def run(job,*args):
        try:
            job.session.guard()
            return method(job,*args)
        except Exception:
            job.session.failed=True
            raise
    return run


def attempt_ids(witness,context):
    key=sha3_512(b'MISAKA/private/FOW1/reg-key/v1'+context).digest()
    return witness,blob(b'MISAKA/miner/certified-registration-key/v1'+key)


def attempt_path(directory,genesis,tx,slot):
    h=blob(b'MISAKA/miner/certified-attempt/v1'+bytes.fromhex(genesis+tx)+slot.to_bytes(8,'big'))
    return directory/('.palw-attempt-'+h+'.json')


class Job:
    def __init__(self,session,index,generation,job,followers,source,inspection,panel):
        self.session=session
        self.started=session.started
        self.index,self.generation=index,generation
        self.job,self.panel=job,panel
        self.done={}
        self.pending=None
        self.reviewed=False
        self.replay_path=None
        self.job_ref=None
        self.assignment=None
        self.authority=None
        self.guard_ids=None
        self.actor={}
        read=session.pins.read
        load=lambda p:parse(session.files[Path(p)])
        reg=self.reg=load(job['request'])
        miner=load(job['mine_request'])
        self.mine=miner['operation']
        self.opening=opening=inspection['jobOpening']
        item=source['jobs'][index]
        self.geometry=item['geometry']
        job_bytes=read(Path(item['job']),32<<10)
        tok=read(Path(source['tokenizer']),32<<20)
        require(sha256(job_bytes).hexdigest()==item['sha256'] and blob(job_bytes)==opening['source']
                and token_commitment(tok)==opening['tokenizer'] and digest64(opening['tokenRoot']),
                'Job or tokenizer differs from native inspection')
        name=w.launch.job_directory(w.launch.job_selector(job['assignment']))
        self.directory=session.root/name
        self.paths={'EXEC':[self.directory/'registration.json'],'Original':[self.directory/'original.json'],
                    'PANEL':[session.archives/'.panel-close'/name/'packet.json'],'G14':[],'Final':[]}
        self.signers=sorted(load(job['panel_signers']),key=lambda a:a['actor'])
        self.fees={'EXEC':[reg['close_funding'],reg['program_funding']]+[load(a['funding']) for a in self.signers],
                   'Original':miner['operation']['fees']+[miner['operation']['supplier']['publication_fee']],
                   'PANEL':[panel[2]]}
        self.award = None
        self.award_block = None
        for worker in followers:
            req=load(worker['request']['path'])
            op=req['operation']
            p=Path(worker['outputPacket'])
            if op['stage']=='replay':
                self.paths['G14'].append(p)
                self.actor[p]=next(a for a in self.signers if a['bond']==op['responsibility']['bond'])
                self.fees[p]=op['fees']+[op['responsibility']['fee']]
            if op['stage']=='award' and session.continuous:
                require(self.award is None and worker['node']==0
                        and worker['watchUntilDaa']==reg['quote']['deadline']+1,
                        'duplicate or changed award watcher')
                self.award=op['source_authority']
                self.paths['Award']=[p]
                self.fees['Award']=op['fees']
            if op['stage']=='final':
                self.paths['Final'].append(p)
                self.fees['Final']=op['fees']
        for row in [reg,miner]+[load(f['request']['path']) for f in followers]:
            require(row['job']==item['job'] and row['tokenizer']==source['tokenizer'] and
                    row['artifact']==source['artifact'] and uint(row['slot']) and row['slot']==index,
                    'wrong worker job input or slot')

    @checked
    def guard(self):
        return True

    def _registration(self,path,point,items,rows):
        s=self.session
        read=s.pins.read
        require(same(parse(read(s.root/'miner-series-authority.json',1<<20)),s.binding),
                'different native series binding')
        if self.pending is None:
            self.exec_selection=deepcopy(s.selected(self.index,deepcopy(point)))
        committee=self.exec_selection
        current=committee['currentGeneration']
        assignment,authority=current['assignment'],current['authority']
        require(current['generation']==self.generation and committee['selectedTip']==point['sink']
                and committee['selectedTipBlueScore']==point['blue'] and committee['nowDaa']==point['daa']
                and digest64(assignment) and digest64(authority) and self.assignment in (None,assignment)
                and self.authority in (None,authority),'wrong selected assignment or clock')
        if self.index:
            require(assignment!=s.jobs[0].job['assignment'] and authority!=s.first_authority,
                    'reused assignment')
        else:
            require(assignment==self.job['assignment'] and authority==s.first_authority,
                    'changed exact selection')
        self.assignment,self.authority=assignment,authority
        journal=registration_path(path,s.genesis,assignment,s.cwd,self.job,s.files)
        read(journal,links=2)
        require(s.pins.pins[journal]==s.pins.pins[path],'different signed registration inode')
        close,program,*payees=items
        n=int.from_bytes(close[635:637],'big')
        context=close[637:637+n]
        require(close[561:563]==b'\0\1' and int.from_bytes(close[563:571],'big')==self.index
                and context.startswith(DOMAIN) and len(close)==637+n+9255 and close[-4628]==1
                and any(close[-9255:-4628]) and any(close[-4627:]),'wrong EXEC scope or missing consent')
        body=context[len(DOMAIN):]
        reg=self.reg
        expected={0:reg['accepted'],1:program[8:72].hex(),2:self.opening['source'],3:close[433:497].hex(),
                  4:close[497:561].hex(),7:reg['beneficiary'],9:self.geometry['class'],10:self.opening['tokenizer'],
                  11:self.opening['tokenRoot'],14:reg['accounting']}
        require(all(digest64(v) and body[k*64:k*64+64].hex()==v for k,v in expected.items()),
                'changed EXEC source, job, model, program or preparation')
        b=15*64
        dims=body[b+2592+32+33:]
        require(body[b:b+2592].hex()==reg['owner_verification_key'] and body[b+2592:b+2624]==bytes(reg['nonce'])
                and int.from_bytes(dims[:4],'big')==len(self.geometry['jobTokenIds'])
                and int.from_bytes(dims[12:16],'big')==reg['decode_limit']
                and int.from_bytes(dims[16:24],'big')==reg['max_leaves']
                and int.from_bytes(dims[32:40],'big')==reg['deadline_exclusive'],'changed EXEC authority or dimensions')
        for payee,signer in zip(payees,self.signers,strict=True):
            require(len(payee)==11986 and actor(payee[8:2600])==signer['actor']
                    and payee[2600:2668]==bond(signer['bond']) and any(payee[-9254:-4627])
                    and any(payee[-4627:]),'wrong authorized payee or consent')
        self.context=context
        self.guard_ids=attempt_ids(next(iter(rows.values()))['signedHash'],context)

    def _attempt(self):
        s=self.session
        attempts=[]
        for tx in self.guard_ids:
            path=attempt_path(self.directory,s.genesis,tx,self.index)
            value=parse(s.pins.read(path,4096))
            cert=value['certificate']
            require(digest64(cert) and same(value,dict(genesis=s.genesis,registration_tx=tx,slot=self.index,
                        close=self.done['EXEC'],certificate=cert)),'foreign certified attempt')
            attempts.append(cert)
        require(attempts[0]==attempts[1],'different certified attempts')

    def _provider(self,path,raw,point,payload):
        s=self.session
        folder=path.parent
        read=s.pins.read
        signed=read(folder/'assignments.borsh',128<<10)
        for name,data in [('assignments.borsh',signed),('packet.json',raw)]:
            seal=parse(read(folder/(name+'.seal'),4096))
            require(same(seal,dict(bytes=len(data),digest=blob(data))),'PANEL seal differs')
        b=parse(read(folder/'binding.json',4096))
        plan=parse(read(folder/'signing-plan.json',64<<10))
        until,digest,fee=self.panel
        rounds=getattr(s.supervisor,'rounds',None)
        selected=getattr(getattr(rounds,'fleet',None),'edge_current',None)
        if self.pending is None:
            target=point['blue']+1
            if selected:
                clock=rounds.selected_panel_clock(point,self.done['EXEC'])
                require(clock['due'] is True and clock['daa']==point['virtual']
                        and clock['blue']>point['blue'],'PANEL not due')
                target=clock['blue']
            self.panel_target=(point['sink'],target)
        require(self.panel_target[0]==point['sink'],'PANEL parent changed')
        require(same(b,dict(genesis=s.genesis,assignment=self.assignment,pinned_block=point['sink'],
                source_parent=point['parent'],exec_close=self.done['EXEC'],panel_blue=self.panel_target[1],
                release_daa=b['release_daa'],watch_until_daa=until,funding_digest=digest,fee_point=fee['point']))
                and uint(b['release_daa']) and point['virtual']<min(until,b['release_daa'])
                and payload==signed and signed[8:72].hex()==self.done['EXEC'],'wrong PANEL packet or binding')
        policy=payload[72:2885]
        require(len(payload)==7576 and policy[216:220]==bytes([1,0,0,0]) and 1<=policy[-1]<=16
                and [policy[k:k+64].hex() for k in range(0,216,72)]==[a['actor'] for a in self.signers]
                and all(any(policy[k+64:k+72]) for k in range(0,216,72))
                and plan['provider_key']==blob(policy[220:-1]) and any(payload[-4627:])
                and plan['policy']==sha3_512(b'MISAKA/private/TB1/PANEL/isolated-policy/v1'+policy).hexdigest(),
                'PANEL policy or provider differs')
        claim=self.job_ref[:64].hex()
        original=self.done['Original']
        manifest=read(s.archives/claim/original/'manifest.json',4096)
        require(same(plan['binding'],b) and plan['version']==1 and plan['params']==s.params
                and plan['consensus_schedule']==s.schedule and plan['parent_blue']==point['blue']
                and plan['parent_daa']==point['daa'] and plan['archives']==str(s.archives)
                and plan['materials']==[[claim,original,blob(manifest)]] and digest64(plan['policy'])
                and digest64(plan['provider_key']),'different signing plan or original materials')

    @checked
    def stage_at(self,purpose,point):
        s=self.session
        read=s.pins.read
        steps = list(GROUPS) + (['Award'] if self.award else [])
        require(self.award_block is None and len(self.done)<len(steps) and purpose==steps[len(self.done)] and digest64(point['sink']) and digest64(point['parent'])
                and all(uint(point[k]) for k in ('daa','blue','virtual')) and point['daa']<=point['virtual'],
                'wrong worker stage or selection')
        if purpose=='Original':
            require(not os.path.lexists(self.directory/'original.json.miss.json'),'ticket missed target')
        paths=[p for p in self.paths[purpose] if os.path.lexists(p)]
        require(len(paths)<=1,'multiple selected G14 outboxes')
        if not paths:
            require(self.pending is None,'lost pending stage')
            return None
        path,=paths
        if purpose=='PANEL' and not os.path.lexists(path.with_name('packet.json.seal')):
            require(self.pending is None,'lost PANEL seal')
            return None
        raw=read(path,512<<10 if purpose=='PANEL' else 64<<20,links=2 if purpose=='EXEC' else 1)
        stage=parse(raw)
        expected={'genesis','pinned_block','source_parent','transactions'}
        if purpose in ('G14','Final','PANEL'):
            expected.add({'G14':'g14_approval','Final':'public_final','PANEL':'common_panel_close'}[purpose])
        producer=None
        if purpose=='Award':
            expected.add('expected_producer_peer')
            producer=self.award['expected_producer_peer']
        require(set(stage)==expected,'unexpected SignedStage metadata')
        rows,ref=packet_rows(stage,purpose,point,s.genesis,self.done.get('EXEC'),self.job_ref,producer=producer)
        require([row['tag'] for row in rows.values()]==(AWARD if purpose=='Award' else GROUPS[purpose]),'different native paid carrier group')
        items=[bytes.fromhex(t['payload']) for t in stage['transactions']]
        fees=self.fees[path if purpose=='G14' else purpose]
        for tx,grant in zip(stage['transactions'],fees,strict=True):
            fee_check(tx,grant)
        if ref is not None:
            require(int.from_bytes(ref[160:168],'big')==self.index,'wrong source Job slot')
        if purpose=='EXEC':
            self._registration(path,point,items,rows)
        if self.index and purpose!='Original':
            binding=parse(read(successor_path(path),1024))
            expected=dict(genesis=s.genesis,predecessor=s.first_authority,
                          assignment=self.assignment,authority=self.authority)
            if s.ordered:
                expected.update(accepted=self.reg['accepted'],max_hops=1)
            require(same(binding,expected),'foreign successor pin')
        if purpose=='Original':
            self._attempt()
            _,reference,producer,supplier=items
            grant=self.mine['supplier']
            fees=b''.join(n.to_bytes(8,'little') for n in grant['response_fees'])
            terms=b''.join(grant[k].to_bytes(8,'little') for k in ('principal','maximum_total_fee','max_until_exclusive'))
            inputs=b''.join(bond(x) for x in grant['response_inputs'])
            require(reference[240:]==self.context and len(producer)==4703
                    and producer[8:76]==bond(self.mine['producer_bond']) and any(producer[76:])
                    and len(supplier)==4920 and supplier[8:76]==bond(grant['bond'])
                    and any(supplier[76:84]) and supplier[84:108]==terms and supplier[140:276]==inputs
                    and supplier[276:292]==fees and supplier[292]==1 and any(supplier[293:]),
                    'wrong Original registration, producer or supplier funding')
        elif purpose=='PANEL':
            self._provider(path,raw,point,items[0])
        elif purpose=='G14':
            reply,_,lot=items
            signer=self.actor[path]
            require(len(reply)==7227 and any(reply[2600:]) and actor(reply[8:2600])==signer['actor']
                    and len(lot)==12522 and lot[136:200]==ref[:64] and lot[200:264].hex()==self.done['Original']
                    and lot[520:584].hex()==signer['actor'] and lot[584:652]==bond(signer['bond'])
                    and lot[676:3268]==reply[8:2600] and any(lot[-9254:-4627]) and any(lot[-4627:]),
                    'G14 output, claim, actor or liability mismatch')
            self.replay_path=path
        elif purpose=='Award':
            original=parse(read(self.paths['Original'][0]))
            require(items[1].hex()==original['transactions'][1]['payload']
                    and items[2][8:]==b''.join(t.to_bytes(4,'little') for t in self.geometry['jobTokenIds']),
                    'changed award registration or prompt disclosure')
        elif purpose=='Final':
            require(items[0]==b'FOW1FN01' and items[2][8:]==b''.join(
                t.to_bytes(4,'little') for t in self.geometry['jobTokenIds']),'wrong Final prompt disclosure')
        record=(purpose,deepcopy(point),rows,ref)
        require(self.pending is None or self.pending==record,'changed parent, witness or claim')
        self.pending=record
        return stage

    @checked
    def review(self,purpose,point,stage):
        require(not self.reviewed and stage is not None and same(self.stage_at(purpose,point),stage),
                'repeated review or different stage')
        require(self.session.supervisor.review(self.index,purpose,deepcopy(point),deepcopy(stage)) is True,
                'shared review refused')
        require(same(self.stage_at(purpose,point),stage),'stage changed during review')
        self.reviewed=True
        return True

    @checked
    def reconcile(self,old,row,result):
        require(self.reviewed and self.pending is not None,'no reviewed paid stage')
        purpose,point,expected,ref=self.pending
        self.stage_at(purpose,point)
        sink=old['sink']
        require(old['parent']==point['sink'] and old['blue']>point['blue'] and digest64(sink)
                and sink==result['includedBlock']==row['parent'] and row['blue']>old['blue']
                and digest64(row['sink']) and row['sink']!=sink and result['matchingSyncedPeers']==8
                and result['notIncluded']==[] and set(result['included'])==expected.keys()
                and len(result['included'])==len(expected)==len(result['transactions']),'wrong accepted group')
        seen=set()
        for item in result['transactions']:
            k=item['transactionId']
            r=item['receipt']
            require(k not in seen and item['state']=='Accepted' and r['transactionId']==k
                    and item['signedHash']==expected[k]['signedHash']==r['signedHash']
                    and r['parent']==sink and r['sources']==[sink] and r['acceptingBlock']==row['sink']
                    and r['acceptingDaa']==row['daa'],'different accepted transaction')
            seen.add(k)
        require(self.session.supervisor.reconcile(self.index,deepcopy(old),deepcopy(row),deepcopy(result)) is True,
                'shared ledger did not reconcile')
        self.session.guard()
        if purpose=='Award':
            self.award_block=sink
        else:
            self.done[purpose]=sink
        if purpose=='Original':
            self.job_ref=ref
        self.reviewed=False
        self.pending=None
        return True
