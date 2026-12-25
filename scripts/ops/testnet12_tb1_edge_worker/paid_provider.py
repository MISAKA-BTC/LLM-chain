"""Prepare the isolated MSKPDV02/09 archive provider. No keys, RPC, writes or launch."""
from testnet12_tb1_trial_limits import NATIVE_SOURCE as COMMIT
from .scope import layout, PAIR, ONE
from copy import deepcopy
from hashlib import blake2b,sha256
from ipaddress import ip_address
from pathlib import Path
from .paid_observer import actor,parse,same,w
from testnet12_public_fence_preflight import digest64,require
from testnet12_tb1_trial_local import dev_address
from testnet12_tb1_isolated_holders import BOND_START,KEY_WIDTH
from testnet12_mad2_room import mass
import testnet12_tb1_edge_paid_inputs as funding
from testnet12_tb1_edge_treasury import BOOT,pos


FEES=('committeeBondConsent','committeeEnrollment','proposalCarrier1','proposalCarrier2',
      'quorumCarrier','capitalAssignmentCarrier','providerCloseBlue','providerCloseGreen')

CLOSE=('providerCloseBlue','providerCloseGreen')
AMOUNT=416_625_000
require(tuple(BOOT)==FEES and CLOSE==FEES[-2:],'changed model or treasury scope')


def estimate(script):
    """One Original in MSKPDV02/09. Match ordinary fund_holder_carrier, no rent or replacement."""
    payload=8+64+3*72+4+2592+1+64+4627
    lengths=dict(payload='00'*payload,inputs=[dict(signatureScript='00'*7226,sigOpCount=1)],
                 outputs=[dict(scriptPublicKey=script)],mass=0)
    compute,transient,_=mass(lengths)
    minimum=compute*10_000//1000
    return compute,transient,max(250_000,minimum+minimum//4)


def check_model_budget(plan):
    limits=plan['feeLimits']
    require(same(limits['maxBootstrapCarrierFees'],{k:BOOT[k] for k in FEES[:-2]})
            and w.integer(limits['maxProviderCloseFeeEach'],'close fee')==BOOT[CLOSE[0]]==BOOT[CLOSE[1]]
            and sum(BOOT.values())==w.integer(limits['maximumBootstrapAndTwoCloseFeesTotal'],'model+provider')
            and w.integer(plan['money']['genesisModelFundingAndClose8'],'model8')==8*AMOUNT,'wrong model8 budget')


def _grants(*,plan,model_rows,worker_wallets,confirmed,views,bindings,protected,aux,cut):
    check_model_budget(plan)
    rows=w.unique(model_rows,'stage')
    labels=w.unique(model_rows,'label')
    payer=w.unique(worker_wallets,'role')['paid-workers-0']
    address=payer['payerAddress']
    script=funding.script(address)
    key=w.absolute(payer['payerKeyFile'])
    require(len(rows)==len(labels)==8 and set(rows)==set(FEES),'wrong model8 stages')
    for stage,r in rows.items():
        require(isinstance(r['label'],str) and r['label'] and
                w.integer(r['allocationTargetSompi'],'allocation')==AMOUNT and
                w.integer(r['feeCapSompi'],'fee cap')==BOOT[stage] and r.get('group','model8')=='model8'
                and ((r['address']!=address and r.get('payerKeyFile')!=key) if stage=='committeeEnrollment'
                     else (r['address']==address and r.get('payerKeyFile',key)==key)),
                'wrong model allocation, cap or payer')
    require(all(x is payer or (x['payerAddress']!=address and w.absolute(x['payerKeyFile'])!=key)
                for x in worker_wallets),'aliased provider payer')
    nodes=confirmed['nodes']
    require(digest64(plan['genesis']) and confirmed['genesis']==plan['genesis'] and
            digest64(cut['sink']) and confirmed['block']==cut['sink'] and
            len(set(nodes))==len(nodes)==len(views)==4 and len(bindings)==layout(plan).fees,
            'provider requires four peers at the common cut and all worker reservations')
    tables=[]
    for records in views:
        table={pos(r['outpoint']):r for r in records}
        require(len(table)==len(records),'duplicate provider observation')
        tables.append(table)
    receipts=w.unique(confirmed['outputs'],'purpose')
    require(receipts.keys()==set(CLOSE[:layout(plan).jobs]),'need purpose specific provider close receipts')
    forbidden={pos(x) for x in protected}|set(bindings)
    require(all(v[-1]!=key for v in bindings.values()),'provider fee payer reused as worker payer')
    grants=[]
    for purpose in CLOSE[:layout(plan).jobs]:
        receipt=receipts[purpose]
        k=pos(receipt)
        grant=rows[purpose]
        require(k[1]==0 and k not in forbidden and b'G14SOWN2'+bytes.fromhex(k[0])+k[1].to_bytes(4,'big') not in aux
                and receipt['label']==receipt['sourceLabel']==grant['label'] and receipt['address']==address
                and w.integer(receipt['amountSompi'],'provider funding')==AMOUNT,'wrong or reserved close receipt')
        forbidden.add(k)
        require(all(k in t for t in tables),'missing selected PANEL input')
        entry=tables[0][k]
        coin=entry['utxoEntry']
        cap=grant['feeCapSompi']
        require(all(same(t[k],entry) for t in tables) and entry['address']==address
                and coin['isCoinbase'] is False and w.integer(coin['amount'],'coin')==AMOUNT
                and 0<w.integer(coin['blockDaaScore'],'acceptance')<=w.integer(cut['daa'],'selected clock')
                and coin['scriptPublicKey']==script and estimate(script)[2]<=cap<AMOUNT,
                'unconfirmed, foreign or insufficient PANEL fee source')
        grants.append(dict(point=deepcopy(entry['outpoint']),output=dict(value=AMOUNT,scriptPublicKey=script),
                           accepting_daa=coin['blockDaaScore'],payer_seed=key,fee_cap=cap))
    return grants


def _inventory(grants):
    return {pos(g['point']):(i,'providerClose',0,g['fee_cap'],g['output']['value'],g['payer_seed'])
            for i,g in enumerate(grants)}


def inventory(**kwargs):
    """Return Supervisor.panel, keyed by the active provider outpoints."""
    return _inventory(_grants(**kwargs))


def _operator(inputs,manifest,verified_public,fee):
    native=inputs['native']
    require(inputs['candidate']['sourceCommit']==COMMIT and type(manifest) is bytes and
            manifest.startswith((b'MSKPDV02', b'MSKPDV09')) and native['manifestSha256']==sha256(manifest).hexdigest()
            and native['premineTxid']==blake2b(sha256(manifest).digest(),key=b'misaka/paid-devnet-1/premine').hexdigest(),
            'wrong ordinary eight-bond manifest')
    pub=[manifest[BOND_START+n*KEY_WIDTH:BOND_START+(n+1)*KEY_WIDTH] for n in range(16)]
    require(len(manifest)==BOND_START+28*KEY_WIDTH+14002 and len(set(pub))==16 and all(len(v)==KEY_WIDTH and any(v) for v in pub)
            and inputs['panel_actors']=={i:actor(pub[2*i+1]) for i in range(1,4)},'different PANEL seats')
    roles=inputs['keys']['holders']
    holder=next(h for h in roles if pos(h['bond'])==(native['premineTxid'],0))
    operator=w.absolute(holder['operatorKey'])
    payer=fee['payer_seed']
    treasury=manifest[BOND_START-KEY_WIDTH:BOND_START]
    require(verified_public[operator]==pub[1] and verified_public[payer] not in [treasury,*pub]
            and funding.script(dev_address(verified_public[payer]))==fee['output']['scriptPublicKey'],
            'unverified provider or payer identity')
    protected=[]
    for h in roles:
        protected.extend([h['ownerKey'],*h.get('operationKeyPaths',{}).values()])
        if h is not holder:protected.append(h['operatorKey'])
        if 'feeKey' in h:protected.append(h['feeKey'])
    require(all(w.absolute(p) not in (operator,payer) for p in protected)
            and all(v['payerKeyFile']!=operator for v in inputs['worker_wallets']),
            'provider or payer aliases a separate holder or worker mandate')
    return operator


def launch_guard(followers,panel_argv,read_commands,shape=PAIR):
    """Pin the order used by Observer.launched(). Records include already exited workers."""
    expected=deepcopy(followers[2])+[list(panel_argv)]
    require(len(expected)==len({tuple(argv) for argv in expected})==len(shape.order),'duplicate or missing command')
    def launched():
        actual=read_commands()
        require(actual==expected,'missing, repeated or changed provider/worker launch')
        return deepcopy(actual)
    return launched


def _provider_window(plan, role, slot, virtual, entries):
    from .first_window import enabled, WINDOWS
    until = role['window']['panelReleaseDaa']
    # G1 has a shorter initial service and its own release offset.
    initial = enabled(plan)
    expected = (WINDOWS[1][0], 457 + 162)[slot] if initial else (
        entries[0]['watch_until_daa'] + 316 if slot else until)
    require(virtual < until == expected and role['window'] == plan['jobs'][slot]['watchWindow'],
            'wrong provider window')
    return until


def options(inputs,prepared,*,panel,model_rows,confirmed,views,manifest,verified_public,followers,
            inspection,cwd,selected,read_commands):
    """Use current worker_path inputs at bind and return the existing Observer keyword arguments."""
    rebuilt=w.assemble(**inputs)
    require(prepared==rebuilt,'worker setup differs from the selected assignments')
    files,miner,argv,bindings=prepared
    require(confirmed['nodes']==inputs['confirmed']['nodes']
            and confirmed['block']==inputs['confirmed']['block']==inputs['cut']['sink'],
            'different worker and provider selected observations')
    forbidden=[*inputs['protected'],*inputs['requirements']['protectedOutpoints'],
               *(h['bond'] for h in inputs['keys']['holders'])]
    grants=_grants(plan=inputs['plan'],model_rows=model_rows,worker_wallets=inputs['worker_wallets'],
                   confirmed=confirmed,views=views,bindings=bindings,protected=forbidden,aux=inputs['aux'],cut=inputs['cut'])
    require(panel.keys()==_inventory(grants).keys()
            and all(same(panel[k],v) for k,v in _inventory(grants).items()),'provider allocation changed since original reservation')
    operator=_operator(inputs,manifest,verified_public,grants[0])
    treasury=manifest[BOND_START-KEY_WIDTH:BOND_START]
    require(w.unique(model_rows,'stage')['committeeEnrollment']['address']==dev_address(treasury),
            'enrollment is separate from provider funding')
    root=Path(inputs['root'])/'panel-worker-preparation'/'provider'
    archive=root/'received-material'
    authority=root/'close-authority.json'
    series=parse(files[Path(miner['manifest']['path'])])
    endpoint=inputs['panel_archive']
    host,port=endpoint.rsplit(':',1)
    host=ip_address(host.strip('[]'))
    require(host.is_loopback and endpoint==(f'[{host}]:{int(port)}' if host.version==6 else f'{host}:{int(port)}')
            and all(int(port) not in node['ports'].values() for node in inputs['topology']['node']),
            'provider listener collides or is not canonical loopback')
    entries=[]
    panel_files={}
    for i,(job,role,fee) in enumerate(zip(series['assignments'],inputs['requirements']['roles'],grants,strict=True)):
        require(job['panel_archive_provider']==endpoint and job['assignment']==role['selector'] and
                job['shared_exec'] is False and 'producer_rpc' not in job and role['slot']==i,
                'provider does not serve the current Individual series')
        path=root/f'provider-close-{i}.json'
        panel_files[path]=w.encode(fee)
        until=_provider_window(inputs['plan'],role,i,inputs['cut']['virtual'],entries)
        entries.append(dict(assignment=job['assignment'],funding=str(path),watch_until_daa=until))
    panel_files[authority]=w.encode(dict(genesis=series['genesis'],entries=entries))
    require(all(len(b)<=64<<10 for b in panel_files.values()),'provider file too large')
    panel_argv=w.arg_prefix(inputs['candidate'],inputs['native'],inputs['topology'],0)+[
        'serve-paid-panel-archives','--listen',endpoint,'--received-material-dir',str(archive),
        '--provider-seed',operator,'--close-authority',str(authority)]
    require(argv==followers[2][0] and all(p not in followers[0] for p in panel_files),
            'changed miner or conflicting provider files')
    return dict(panel_files=panel_files,panel_argv=panel_argv,followers=followers,inspection=inspection,
                cwd=cwd,selected=selected,launched=launch_guard(followers,panel_argv,read_commands,layout(inputs['plan'])))


def funding_history(p, report, history, opening):
    """Keep the complete eight-peer observation pinned across all stages."""
    chain = funding.selected(history, opening)
    route = list(chain.blocks)
    anchor, ready, checkpoint = p['anchor'], p['cut']['sink'], report['block']
    require(len(route) > 26 and route[10] == anchor and route[26] == ready
            and chain.header(anchor)['acceptedIdMerkleRoot'] == p['recoveryAcceptedRoot']
            and checkpoint in chain.blocks and chain.blue(ready) < chain.blue(checkpoint),
            'missing original recovery or funding checkpoint')
    previous = ready
    for receipt in report['receipts']:
        txid = receipt['transactionId']
        included, accepted = receipt['includedBlock'], receipt['acceptingBlock']
        require(txid in chain.transactions and chain.transactions[txid][0] == included
                and chain.accepted.get(txid) == accepted and chain.blue(previous) < chain.blue(included)
                and chain.header(accepted)['acceptedIdMerkleRoot'] == receipt['acceptedRoot']
                and chain.daa(accepted) == receipt['acceptingDaa']
                and funding.transaction_hash(chain.transactions[txid][1]) == receipt['signedHash'],
                'funding receipt left selected history')
        previous = accepted
    require(previous == checkpoint, 'funding checkpoint moved')
    return chain


def reselect(p,report,report_pin,history,peers,cut,*,opening,shape=PAIR):
    """Recheck only the active Job and provider coins after the model stages.

    report_pin must have been retained independently at the completed 49-output
    checkpoint. Capture begins at the original isolated opening, including
    recovery and all 49 receipts. Never repin a truncated peer observation.
    """
    require(funding.pin(report)==report_pin and report['planSha256']==funding.pin(p)
            and report['status']=='CONFIRMED' and report['block']==report['confirmed']['block']
            and p['identity']['network']=='devnet-1' and p['identity']['sourceCommit']==COMMIT
            and p['identity']['genesis']==report['confirmed']['genesis'] and len(set(p['peers']))==8
            and p['peers'][:4]==report['confirmed']['nodes'],'wrong original funding checkpoint')
    rows=p['chain']['requirements']
    require(len(rows)==len(report['confirmed']['outputs'])==len(report['receipts'])==49
            and [r['stage'] for r in rows[:9]]==['modelBinding',*FEES]
            and {r['stage'] for r in rows[9:]}==set(w.STAGES),'wrong original purpose inventory')
    chain=funding_history(p,report,history,opening)
    block,virtual=funding.observe(p,history,chain,peers)
    require(block==cut['sink'] and virtual==w.integer(cut['virtual'],'virtual')
            and chain.daa(block)==w.integer(cut['daa'],'selected DAA') and chain.blue(block)==w.integer(cut['blue'],'selected Blue')
            and chain.header(block)['hash']==block and chain.blocks[block]['verboseData']['selectedParentHash']==cut['parent'],
            'wrong worker binding cut')
    require(shape in (ONE, PAIR), 'wrong funding shape')
    def active(row):
        return shape == PAIR or row['stage'] == CLOSE[0] or row['label'].startswith('owner6.')
    needed=[]
    for i,(r,out,receipt) in enumerate(zip(rows,report['confirmed']['outputs'],report['receipts'],strict=True)):
        require(out['purpose']==r['stage'] and out['label']==out['sourceLabel']==receipt['label']==r['label']
                and out['amountSompi']==r['allocationTargetSompi'] and out['address']==r['address']
                and pos(out)==(receipt['transactionId'],0),'receipt does not match original purpose')
        if i>=7 and active(r):
            needed.append(funding.coin(receipt['transactionId'],0,out['amountSompi'],out['address'],receipt['acceptingDaa']))
    # Do not infer any disposition of modelBinding or the six bootstrap coins.
    views=funding.reconcile(peers,chain,needed,set())
    def current(purposes,count):
        prior,original=funding.subset(report,purposes)
        if shape == ONE:
            prior=dict(prior,outputs=[x for x in prior['outputs'] if x['label'].startswith('owner6.') or x['purpose']==CLOSE[0]])
        keys={pos(r) for r in prior['outputs']}
        original=[[x for x in v if pos(x['outpoint']) in keys] for v in original]
        require(len(keys)==count and keys.isdisjoint(map(tuple,p['protected'])),'shared or missing provider/worker coins')
        kept=[[r for r in v if pos(r['outpoint']) in keys] for v in views[:4]]
        index=lambda v:sorted(v,key=lambda r:pos(r['outpoint']))
        require(all(same(index(a),index(b)) for a,b in zip(original,kept,strict=True)),'changed funding observation')
        return dict(prior,block=block),kept
    return current(list(w.STAGES),shape.fees),current(CLOSE[:shape.jobs],shape.jobs)


def inspection_input(options):
    """Existing mining inspect-paid-inputs Manifest.inputs member, no inspection performed."""
    path=options['panel_argv'][-1]
    require(options['panel_argv'][-2]=='--close-authority' and Path(path) in options['panel_files'],
            'unbound provider inspection')
    return dict(label='panel-provider-close',path=path,kind='panel_provider')
